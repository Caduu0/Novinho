//! Voz via LiveKit. Captura, reprodução e processamento (AEC/AGC/NS) ficam com o
//! `PlatformAudio` do SDK (WASAPI), então não há cpal nem DSP próprio aqui.
//!
//! Tudo roda numa thread dedicada com runtime tokio; a UI conversa por canais.

use std::{
    collections::HashSet,
    sync::mpsc::Sender,
    thread,
    time::Duration,
};

use livekit::{
    prelude::*,
    options::VideoEncoding,
    track::{LocalAudioTrack, LocalTrack, LocalVideoTrack, TrackSource},
    webrtc::video_source::{native::NativeVideoSource, RtcVideoSource, VideoResolution},
    PlatformAudio, Room, RoomEvent, RoomOptions,
};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

pub mod capture;
pub mod keys;
pub mod screen;
use capture::Capture;
use keys::{key_down, DEFAULT_PTT_VK};
use screen::{max_bitrate, Res, ShareQuality};

#[derive(Debug)]
pub enum VoiceCmd {
    Join { url: String, token: String },
    Leave,
    /// Mudo manual (botão).
    SetMuted(bool),
    /// Ensurdecer: cancela a assinatura do áudio dos outros.
    SetDeafened(bool),
    /// Push-to-talk: só transmite enquanto a tecla estiver apertada.
    SetPtt(bool),
    /// Tecla do push-to-talk (código virtual de tecla do Windows).
    SetPttKey(i32),
    /// Dispositivos de áudio por nome ("" = padrão do Windows). Vale na hora, mesmo em call.
    SetDevices { mic: String, speaker: String },
    /// Começa a transmitir uma janela ou monitor (ids de `screen::list_sources`).
    StartShare { source_id: u64, monitor: bool, quality: ShareQuality },
    StopShare,
    /// Interno: a captura morreu sozinha (janela fechada etc.).
    ShareEnded(String),
}

#[derive(Debug, Clone)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub speaking: bool,
    pub local: bool,
    /// Está transmitindo a tela.
    pub sharing: bool,
}

#[derive(Debug)]
pub enum VoiceEvent {
    Joined,
    /// Microfone capturando (pode demorar até alguém entrar na sala; ver `try_start_recording`).
    MicReady,
    Left,
    Peers(Vec<Peer>),
    Error(String),
    ShareStarted,
    /// Transmissão encerrada; `Some(motivo)` quando não foi pedido pelo usuário.
    ShareStopped(Option<String>),
}

#[derive(Clone)]
pub struct VoiceHandle {
    tx: UnboundedSender<VoiceCmd>,
}

impl VoiceHandle {
    pub fn send(&self, cmd: VoiceCmd) {
        let _ = self.tx.send(cmd);
    }
}

/// Nomes dos microfones e das saídas de áudio disponíveis (o primeiro de cada lista é o padrão do Windows).
pub fn list_devices() -> (Vec<String>, Vec<String>) {
    match PlatformAudio::new() {
        Ok(a) => (
            a.recording_devices().map(|d| d.name).collect(),
            a.playout_devices().map(|d| d.name).collect(),
        ),
        Err(_) => (Vec::new(), Vec::new()),
    }
}

/// Aplica os dispositivos escolhidos (índice 0 quando o nome não existe mais = padrão).
fn apply_devices(audio: &PlatformAudio, mic: &str, speaker: &str) {
    let rec = audio.recording_devices().find(|d| !mic.is_empty() && d.name == mic).map(|d| d.index).unwrap_or(0);
    let _ = audio.set_recording_device_by_index(rec);
    if audio.playout_devices().count() > 0 {
        let play = audio.playout_devices().find(|d| !speaker.is_empty() && d.name == speaker).map(|d| d.index).unwrap_or(0);
        let _ = audio.set_playout_device_by_index(play);
    }
}

pub fn spawn(events: Sender<VoiceEvent>) -> VoiceHandle {
    let (tx, rx) = unbounded_channel();
    let tx2 = tx.clone();
    thread::Builder::new()
        .name("novinho-voice".into())
        .spawn(move || {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
                .expect("runtime de voz");
            rt.block_on(Engine::new(events, tx2).run(rx));
        })
        .expect("thread de voz");
    VoiceHandle { tx }
}

struct Session {
    room: Room,
    track: LocalAudioTrack,
    /// Mantém o ADM vivo enquanto estivermos na call.
    audio: PlatformAudio,
    rx: UnboundedReceiver<RoomEvent>,
    speaking: HashSet<String>,
    /// Captura do microfone já iniciada?
    recording: bool,
}

struct Engine {
    events: Sender<VoiceEvent>,
    self_tx: UnboundedSender<VoiceCmd>,
    /// Transmissão de tela em andamento: captura + id da faixa publicada.
    share: Option<(Capture, TrackSid)>,
    session: Option<Session>,
    muted: bool,
    deafened: bool,
    ptt: bool,
    ptt_vk: i32,
    ptt_down: bool,
    mic: String,
    speaker: String,
    /// Último estado aplicado à track (evita chamadas repetidas).
    applied_mute: Option<bool>,
}

impl Engine {
    fn new(events: Sender<VoiceEvent>, self_tx: UnboundedSender<VoiceCmd>) -> Self {
        Self {
            events,
            self_tx,
            share: None,
            session: None,
            muted: false,
            deafened: false,
            ptt: false,
            ptt_vk: DEFAULT_PTT_VK,
            ptt_down: false,
            mic: String::new(),
            speaker: String::new(),
            applied_mute: None,
        }
    }

    fn emit(&self, e: VoiceEvent) {
        let _ = self.events.send(e);
    }

    async fn run(mut self, mut cmds: UnboundedReceiver<VoiceCmd>) {
        let mut tick = tokio::time::interval(Duration::from_millis(25));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // Só acorda para olhar a tecla quando precisa (em call + PTT).
            let need_tick = self.session.is_some() && self.ptt;
            tokio::select! {
                cmd = cmds.recv() => match cmd {
                    Some(c) => self.on_cmd(c).await,
                    None => { self.leave().await; return; }
                },
                ev = async {
                    match self.session.as_mut() {
                        Some(s) => s.rx.recv().await,
                        None => std::future::pending().await,
                    }
                } => match ev {
                    Some(ev) => self.on_room_event(ev).await,
                    None => self.leave().await,
                },
                _ = async { if need_tick { tick.tick().await; } else { std::future::pending::<()>().await } } => {
                    let down = key_down(self.ptt_vk);
                    if down != self.ptt_down {
                        self.ptt_down = down;
                        self.apply_mute();
                    }
                }
            }
        }
    }

    async fn on_cmd(&mut self, cmd: VoiceCmd) {
        match cmd {
            VoiceCmd::Join { url, token } => {
                // Trocar de canal: fecha a sala antiga SEM emitir `Left`. Senão a UI avisaria o
                // servidor "saí da voz" depois de ele já ter registrado o canal novo.
                self.close_session().await;
                if let Err(e) = self.join(&url, &token).await {
                    self.emit(VoiceEvent::Error(e));
                }
            }
            VoiceCmd::Leave => self.leave().await,
            VoiceCmd::SetMuted(m) => {
                self.muted = m;
                self.apply_mute();
            }
            VoiceCmd::SetDeafened(d) => {
                self.deafened = d;
                self.apply_deafen();
            }
            VoiceCmd::SetPtt(p) => {
                self.ptt = p;
                self.ptt_down = false;
                self.apply_mute();
            }
            VoiceCmd::SetDevices { mic, speaker } => {
                self.mic = mic;
                self.speaker = speaker;
                if let Some(s) = self.session.as_mut() {
                    // Troca ao vivo: para a captura, muda os dispositivos e volta a capturar.
                    let _ = s.audio.stop_recording();
                    apply_devices(&s.audio, &self.mic, &self.speaker);
                    s.recording = s.audio.start_recording().is_ok();
                }
            }
            VoiceCmd::SetPttKey(vk) => {
                self.ptt_vk = vk;
                self.ptt_down = false;
                self.apply_mute();
            }
            VoiceCmd::StartShare { source_id, monitor, quality } => {
                if let Err(e) = self.start_share(source_id, monitor, quality).await {
                    self.emit(VoiceEvent::ShareStopped(Some(e)));
                }
            }
            VoiceCmd::StopShare => self.stop_share(None).await,
            VoiceCmd::ShareEnded(why) => self.stop_share(Some(why)).await,
        }
    }

    async fn start_share(&mut self, source_id: u64, monitor: bool, quality: ShareQuality) -> Result<(), String> {
        let quality = quality.validate()?;
        if self.share.is_some() {
            self.stop_share(None).await;
        }
        let Some(s) = &self.session else {
            return Err("entre numa call para transmitir".into());
        };
        let (mw, mh) = match quality.res {
            Res::P720 => (1280, 720),
            Res::P1080 => (1920, 1080),
        };
        let video = NativeVideoSource::new(VideoResolution { width: mw, height: mh }, true);
        let tx = self.self_tx.clone();
        let cap = Capture::start(source_id, monitor, quality, video.clone(), move |why| {
            let _ = tx.send(VoiceCmd::ShareEnded(why));
        })?;
        let track = LocalVideoTrack::create_video_track("tela", RtcVideoSource::Native(video));
        let publ = s
            .room
            .local_participant()
            .publish_track(
                LocalTrack::Video(track),
                TrackPublishOptions {
                    source: TrackSource::Screenshare,
                    video_encoding: Some(VideoEncoding {
                        max_bitrate: max_bitrate(quality),
                        max_framerate: quality.fps as f64,
                    }),
                    simulcast: false,
                    ..Default::default()
                },
            )
            .await;
        match publ {
            Ok(p) => {
                self.share = Some((cap, p.sid()));
                self.emit(VoiceEvent::ShareStarted);
                self.emit_peers();
                Ok(())
            }
            Err(e) => {
                cap.stop();
                Err(format!("publicar tela: {e}"))
            }
        }
    }

    async fn stop_share(&mut self, why: Option<String>) {
        let Some((cap, sid)) = self.share.take() else { return };
        cap.stop();
        if let Some(s) = &self.session {
            let _ = s.room.local_participant().unpublish_track(&sid).await;
        }
        self.emit(VoiceEvent::ShareStopped(why));
        self.emit_peers();
    }

    async fn join(&mut self, url: &str, token: &str) -> Result<(), String> {
        let audio = PlatformAudio::new().map_err(|e| format!("áudio: {e}"))?;
        let (room, rx) = Room::connect(url, token, RoomOptions::default())
            .await
            .map_err(|e| format!("conexão de voz: {e}"))?;
        let track = LocalAudioTrack::create_audio_track("mic", audio.rtc_source());
        // Seleciona explicitamente os dispositivos padrão (índice 0 = padrão do Windows).
        let n_rec = audio.recording_devices().count();
        let n_play = audio.playout_devices().count();
        if n_rec == 0 {
            return Err("nenhum microfone encontrado".into());
        }
        let _ = n_play;
        apply_devices(&audio, &self.mic, &self.speaker);
        // Com o AEC embutido do Windows, a captura só inicia depois que a reprodução está
        // ativa, e o WebRTC só liga a reprodução quando chega áudio remoto. Sozinho na sala
        // ninguém ouve você, então tentamos de novo quando alguém entra (try_start_recording).
        let recording = audio.start_recording().is_ok();
        room.local_participant()
            .publish_track(
                LocalTrack::Audio(track.clone()),
                TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() },
            )
            .await
            .map_err(|e| format!("publicar microfone: {e}"))?;
        self.session = Some(Session { room, track, audio, rx, speaking: HashSet::new(), recording });
        self.applied_mute = None;
        self.apply_mute();
        self.apply_deafen();
        self.emit(VoiceEvent::Joined);
        self.emit_peers();
        Ok(())
    }

    /// Fecha a sessão atual, se houver. Devolve se havia uma.
    async fn close_session(&mut self) -> bool {
        if let Some((cap, _)) = self.share.take() {
            cap.stop();
            self.emit(VoiceEvent::ShareStopped(None));
        }
        match self.session.take() {
            Some(s) => {
                let _ = s.audio.stop_recording();
                let _ = s.room.close().await;
                true
            }
            None => false,
        }
    }

    async fn leave(&mut self) {
        if self.close_session().await {
            self.emit(VoiceEvent::Left);
        }
    }

    fn should_mute(&self) -> bool {
        self.muted || (self.ptt && !self.ptt_down)
    }

    fn apply_mute(&mut self) {
        let want = self.should_mute();
        if self.applied_mute == Some(want) {
            return;
        }
        if let Some(s) = &self.session {
            if want {
                s.track.mute();
            } else {
                s.track.unmute();
            }
            self.applied_mute = Some(want);
        }
    }

    fn apply_deafen(&self) {
        if let Some(s) = &self.session {
            for p in s.room.remote_participants().values() {
                for publ in p.track_publications().values() {
                    // Vídeo de tela só é assinado ao clicar em Assistir.
                    if publ.source() != TrackSource::Screenshare {
                        publ.set_subscribed(!self.deafened);
                    }
                }
            }
        }
    }

    fn try_start_recording(&mut self) {
        if let Some(s) = self.session.as_mut() {
            if !s.recording && s.audio.start_recording().is_ok() {
                s.recording = true;
                self.emit(VoiceEvent::MicReady);
            }
        }
    }

    fn emit_peers(&self) {
        let Some(s) = &self.session else { return };
        let lp = s.room.local_participant();
        let me = lp.identity().to_string();
        let mut peers = vec![Peer {
            speaking: s.speaking.contains(&me),
            id: me,
            name: lp.name(),
            local: true,
            sharing: self.share.is_some(),
        }];
        for p in s.room.remote_participants().values() {
            let id = p.identity().to_string();
            let sharing = p
                .track_publications()
                .values()
                .any(|t| t.source() == TrackSource::Screenshare);
            peers.push(Peer { speaking: s.speaking.contains(&id), id, name: p.name(), local: false, sharing });
        }
        self.emit(VoiceEvent::Peers(peers));
    }

    async fn on_room_event(&mut self, ev: RoomEvent) {
        match ev {
            RoomEvent::ActiveSpeakersChanged { speakers } => {
                if let Some(s) = self.session.as_mut() {
                    s.speaking = speakers.iter().map(|p| p.identity().to_string()).collect();
                }
                self.emit_peers();
            }
            RoomEvent::ParticipantConnected(_) | RoomEvent::ParticipantDisconnected(_) => {
                self.emit_peers();
            }
            // Áudio remoto chegando = reprodução ligada = podemos capturar.
            RoomEvent::TrackSubscribed { .. } => self.try_start_recording(),
            // Quem entra depois de ensurdecermos não deve ser ouvido.
            RoomEvent::TrackPublished { publication, .. } => {
                if self.deafened {
                    publication.set_subscribed(false);
                }
            }
            RoomEvent::Disconnected { .. } => self.leave().await,
            _ => {}
        }
    }
}
