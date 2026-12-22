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
    options::{DegradationPreference, VideoEncoding},
    track::{LocalAudioTrack, LocalTrack, LocalVideoTrack, TrackSource},
    webrtc::{
        audio_frame::AudioFrame,
        audio_source::{native::NativeAudioSource, AudioSourceOptions, RtcAudioSource},
        video_source::{native::NativeVideoSource, RtcVideoSource, VideoResolution},
    },
    PlatformAudio, Room, RoomEvent, RoomOptions,
};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

pub mod capture;
pub mod cursor;
pub mod ducking;
pub mod keys;
/// Volume do microfone (0 a 200 %), aplicado nas amostras antes do WebRTC e no teste de microfone.
static MIC_GAIN_PCT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(100);

#[cfg(windows)]
unsafe extern "C" {
    fn novinho_set_mic_gain(gain: f64);
}

pub fn set_mic_gain(pct: u32) {
    let pct = pct.min(200);
    MIC_GAIN_PCT.store(pct, std::sync::atomic::Ordering::Relaxed);
    #[cfg(windows)]
    unsafe {
        novinho_set_mic_gain(pct as f64 / 100.0)
    };
}

pub(crate) fn mic_gain() -> f32 {
    MIC_GAIN_PCT.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0
}

pub mod camera;
pub mod mic_test;
pub mod sound;
pub mod proc_audio;
pub mod remote;
pub mod screen;
pub mod viewer;
pub use viewer::{take_frame, VideoFrameRgba};
use capture::Capture;
use keys::{chord_down, DEFAULT_PTT_VK};
use screen::{max_bitrate, Res, ShareQuality};

#[derive(Debug)]
pub enum VoiceCmd {
    Join { url: String, token: String },
    Leave,
    /// O app vai fechar: sai da call e avisa por aqui quando a sala já foi deixada.
    LeaveAndTell(std::sync::mpsc::Sender<()>),
    /// Mudo manual (botão).
    SetMuted(bool),
    /// Ensurdecer: cancela a assinatura do áudio dos outros.
    SetDeafened(bool),
    /// Mute imposto por moderador (microfone, fone): aparece em vermelho para todos.
    SetForced { mic: bool, deaf: bool },
    /// Quem um moderador mutou, segundo o SERVIDOR (identidade → microfone, fone). Cada app silencia
    /// essas pessoas do seu lado, então vale mesmo que o app delas não obedeça.
    SetSilenced(std::collections::HashMap<String, (bool, bool)>),

    /// Push-to-talk: só transmite enquanto a tecla estiver apertada.
    SetPtt(bool),
    /// Tecla do push-to-talk (código virtual de tecla do Windows).
    SetPttKey(i32),
    /// Dispositivos de áudio por nome ("" = padrão do Windows). Vale na hora, mesmo em call.
    SetDevices { mic: String, speaker: String },
    /// Começa a transmitir uma janela ou monitor (ids de `screen::list_sources`).
    StartShare { source_id: u64, monitor: bool, quality: ShareQuality, cursor: bool, sound: bool },

    StopShare,
    /// Volume geral de tudo que eu ouço (0 a 300, 100 = normal); soma-se ao volume pessoal de cada um.
    SetMasterVolume(u32),
    /// Volume pessoal de alguém (id = identidade; pct 0 a 300, 100 = normal). Só para quem ouve.
    SetVolume { peer: String, pct: u32 },
    /// Volume do SOM DA TRANSMISSÃO de alguém, só para quem assiste (0 = mudo, 100 = normal, até 300).
    SetShareVolume { peer: String, pct: u32 },
    /// Assistir à transmissão de um participante (id = identidade).
    Watch(String),
    Unwatch,
    /// Teste de microfone: enquanto ligado, ninguém na call me ouve e eu não ouço a call.
    SetMicTest(bool),
    /// Interno: a captura morreu sozinha (janela fechada etc.).
    ShareEnded(String),
    /// Liga a câmera (nome do aparelho; vazio = a primeira).
    StartCamera(String),
    StopCamera,
    CameraEnded(String),
}

#[derive(Debug, Clone)]
pub struct Peer {
    pub id: String,
    pub name: String,
    pub speaking: bool,
    pub local: bool,
    /// Está transmitindo a tela.
    pub sharing: bool,
    /// Câmera ligada (publicada).
    pub camera: bool,
    /// Microfone mutado (pelo botão) e fone mutado: o que os outros veem como ícone.
    pub muted: bool,
    pub deafened: bool,
    /// O mudo foi imposto por um moderador (ícones vermelhos em vez de cinza).
    pub forced: bool,
}

/// Avisos sonoros de eventos da call (a UI decide o som).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Cue {
    PeerJoined,
    PeerLeft,
    WatcherJoined,
    WatcherLeft,
}

#[derive(Debug)]
pub enum VoiceEvent {
    Joined,
    /// Microfone capturando (pode demorar até alguém entrar na sala; ver `try_start_recording`).
    MicReady,
    /// O que o computador tinha ao entrar na call (sem microfone ou sem fone também dá para entrar).
    Devices { mic: bool, speaker: bool },
    Left,
    Peers(Vec<Peer>),
    Error(String),
    ShareStarted,
    /// Há um quadro novo para `take_frame()`.
    FrameReady,
    /// Estado de quem estamos assistindo (`ok=false`: parou ou falhou).
    Watching { peer: String, ok: bool },
    /// Transmissão encerrada; `Some(motivo)` quando não foi pedido pelo usuário.
    ShareStopped(Option<String>),
    /// Alguém entrou/saiu da call ou começou/parou de assistir à minha transmissão.
    Cue(Cue),
    /// A câmera ligou / desligou (`Some(motivo)` quando não foi pedido).
    CameraStarted,
    CameraStopped(Option<String>),
    /// Há quadros novos de câmera para `viewer::take_cam_frames()`.
    CamFrames,
}

/// A biblioteca de voz manda o aviso de mudo/desmudo ao servidor em tarefas soltas: dois cliques
/// seguidos podiam chegar trocados, e o servidor ficava achando o microfone fechado (ninguém ouvia).
/// Por isso um aviso só sai este tempo depois do anterior.
const MUTE_GAP: Duration = Duration::from_millis(350);

/// Quanto falta esperar para mandar o próximo aviso. `None` = pode mandar já.
fn mute_wait(last: Option<std::time::Instant>, now: std::time::Instant) -> Option<Duration> {
    MUTE_GAP.checked_sub(now.saturating_duration_since(last?)).filter(|d| !d.is_zero())
}

/// Como mostrar outra pessoa: (microfone mudo, fone mudo, imposto por moderador).
///
/// `meta` é o que o app dela publicou no perfil e pode ficar desatualizado (era o "mudo fantasma":
/// ícone aparecendo quando calada e sumindo quando falava). Por isso só vale se a faixa do microfone
/// está mesmo fechada. `server` é o mudo imposto por moderador (microfone, fone).
fn remote_state(meta: &str, mic_off: bool, speaking: bool, server: (bool, bool)) -> (bool, bool, bool) {
    let closed = mic_off && !speaking;
    let deaf = server.1 || (closed && meta.contains('d'));
    let muted = server.0 || deaf || (closed && meta.contains('m'));
    (muted, deaf, server.0 || server.1)
}

#[derive(Clone)]
pub struct VoiceHandle {

    tx: UnboundedSender<VoiceCmd>,
}

impl VoiceHandle {
    pub fn send(&self, cmd: VoiceCmd) {
        let _ = self.tx.send(cmd);
    }

    /// Sai da call e espera terminar, no máximo `limit`. `false` = não deu tempo (o app fecha assim mesmo;
    /// o servidor de voz percebe a queda sozinho).
    pub fn leave_and_wait(&self, limit: std::time::Duration) -> bool {
        let (done, wait) = std::sync::mpsc::channel();
        self.send(VoiceCmd::LeaveAndTell(done));
        wait.recv_timeout(limit).is_ok()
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
    /// Entrou sem microfone: nada é publicado e a pessoa aparece muda.
    no_mic: bool,
}

struct CamState {
    cap: camera::Camera,
    sid: TrackSid,
}

pub(crate) struct ShareAudio {
    pa: Option<proc_audio::ProcAudio>,
    sid: TrackSid,
    task: tokio::task::JoinHandle<()>,
}

struct ShareState {
    /// Fonte de vídeo publicada: ao trocar de tela, a captura nova alimenta a MESMA faixa.
    video: NativeVideoSource,
    quality: ShareQuality,
    cap: Capture,
    sid: TrackSid,
    audio: Option<ShareAudio>,
}

impl ShareAudio {
    pub(crate) fn stop(mut self) {
        self.task.abort();
        if let Some(p) = self.pa.take() {
            p.stop();
        }
    }
}

impl ShareState {
    fn stop(self) {
        self.cap.stop();
        if let Some(mut a) = self.audio {
            a.task.abort();
            if let Some(p) = a.pa.take() {
                p.stop();
            }
        }
    }
}

/// Faixas de transmissão de tela (vídeo e o áudio dela): só chegam sob demanda (Assistir).
fn is_share(s: TrackSource) -> bool {
    s == TrackSource::Screenshare || s == TrackSource::ScreenshareAudio
}

/// Liga ou desliga o recebimento de uma faixa que já existe na sala.
/// Cancelar a assinatura e assinar de novo não funciona: a biblioteca de voz não entrega a faixa pela segunda vez
/// (a transmissão ficava em "Carregando" e o volume pessoal parava de valer). Por isso a faixa que já chegou
/// só é pausada, e o servidor de voz para de enviar enquanto isso.
fn receive(publ: &RemoteTrackPublication, on: bool) {
    if on {
        if !publ.is_desired() {
            publ.set_subscribed(true);
        }
        publ.set_enabled(true);
    } else if publ.is_subscribed() {
        publ.set_enabled(false);
    }
    // ainda não chegou e não é para receber: `TrackSubscribed` pausa quando chegar
}

/// Publica na sala o áudio do programa `pid` (ou, na tela inteira, de tudo menos o Novinho).
pub(crate) async fn share_audio(room: &Room, pid: Option<u32>, monitor: bool) -> Option<ShareAudio> {
    // As opções de uma fonte de áudio valem para o processador de voz INTEIRO do WebRTC. Com o
    // padrão (tudo desligado), começar a transmitir desligava o ganho automático e o filtro de
    // ruído do MICROFONE, e a voz de quem transmitia ficava baixa. Esta fonte não passa pelo
    // processador; os valores aqui só mantêm o microfone como estava.
    let options = AudioSourceOptions { echo_cancellation: true, noise_suppression: true, auto_gain_control: true };
    let src = NativeAudioSource::new(options, proc_audio::SAMPLE_RATE, proc_audio::CHANNELS, 200);

    let (tx, mut rx) = unbounded_channel::<Vec<i16>>();
    let pa = match proc_audio::ProcAudio::start(pid, !monitor, move |c| {
        let _ = tx.send(c.to_vec());
    }) {
        Ok(p) => p,
        Err(e) => {
            log::warn!("áudio da transmissão: {e}");
            return None;
        }
    };
    let src2 = src.clone();
    let task = tokio::spawn(async move {
        while let Some(data) = rx.recv().await {
            let frame = AudioFrame {
                data: data.into(),
                sample_rate: proc_audio::SAMPLE_RATE,
                num_channels: proc_audio::CHANNELS,
                samples_per_channel: proc_audio::SAMPLE_RATE / 100,
            };
            if src2.capture_frame(&frame).await.is_err() {
                break;
            }
        }
    });
    let track = LocalAudioTrack::create_audio_track("tela-audio", RtcAudioSource::Native(src));
    let publ = room
        .local_participant()
        .publish_track(
            LocalTrack::Audio(track),
            TrackPublishOptions { source: TrackSource::ScreenshareAudio, ..Default::default() },
        )
        .await;
    match publ {
        Ok(p) => Some(ShareAudio { pa: Some(pa), sid: p.sid(), task }),
        Err(e) => {
            log::warn!("publicar áudio da transmissão: {e}");
            task.abort();
            pa.stop();
            None
        }
    }
}

struct Engine {
    events: Sender<VoiceEvent>,
    self_tx: UnboundedSender<VoiceCmd>,
    /// Transmissão de tela em andamento: captura + id da faixa publicada.
    share: Option<ShareState>,
    /// Quem estamos assistindo e a tarefa que lê os quadros (nasce quando a faixa é assinada).
    watch: Option<(String, Option<tokio::task::JoinHandle<()>>)>,
    /// Volume pessoal por pessoa (%), aplicado de novo toda vez que a faixa de áudio dela chega.
    volumes: std::collections::HashMap<String, u32>,
    /// Volume geral de saída (padrão 70 %).
    master: u32,
    cam: Option<CamState>,
    cam_readers: std::collections::HashMap<String, tokio::task::JoinHandle<()>>,
    /// Volume do som da transmissão por pessoa (%), separado do volume da voz.
    share_volumes: std::collections::HashMap<String, u32>,
    session: Option<Session>,
    /// Transmitir com o som do programa/tela?
    share_sound: bool,
    /// Quem está assistindo à MINHA transmissão (identidades).

    watchers: HashSet<String>,
    /// Teste de microfone em andamento (força mudo + fone mudo, sem mexer nos botões).
    testing: bool,
    forced_mic: bool,
    forced_deaf: bool,
    /// Mutados por moderador, segundo o servidor (identidade → microfone, fone).
    silenced: std::collections::HashMap<String, (bool, bool)>,
    muted: bool,

    deafened: bool,
    ptt: bool,
    ptt_vk: i32,
    ptt_down: bool,
    mic: String,
    speaker: String,
    /// Último estado aplicado à track (evita chamadas repetidas).
    applied_mute: Option<bool>,
    /// Quando saiu o último aviso de mudo, e quando aplicar o que ficou esperando.
    mute_sent: Option<std::time::Instant>,
    mute_due: Option<std::time::Instant>,
    /// Estado "mudo/surdo" que deve estar no perfil da sala (sempre o mais recente) e a trava que
    /// serializa os envios: sem isso, duas mudanças seguidas podiam chegar fora de ordem e deixar
    /// o ícone de mutado preso para os outros.
    meta_latest: std::sync::Arc<std::sync::Mutex<String>>,
    meta_gate: std::sync::Arc<tokio::sync::Mutex<()>>,
}

impl Engine {
    fn new(events: Sender<VoiceEvent>, self_tx: UnboundedSender<VoiceCmd>) -> Self {
        Self {
            events,
            self_tx,
            share: None,
            watch: None,
            volumes: Default::default(),
            master: 70,
            cam: None,
            cam_readers: Default::default(),
            share_volumes: Default::default(),
            session: None,
            share_sound: true,
            watchers: HashSet::new(),

            testing: false,
            muted: false,
            deafened: false,
            forced_mic: false,
            forced_deaf: false,
            silenced: Default::default(),
            ptt: false,

            ptt_vk: DEFAULT_PTT_VK,
            ptt_down: false,
            mic: String::new(),
            speaker: String::new(),
            applied_mute: None,
            mute_sent: None,
            mute_due: None,
            meta_latest: Default::default(),
            meta_gate: Default::default(),
        }
    }

    fn emit(&self, e: VoiceEvent) {
        let _ = self.events.send(e);
    }

    async fn run(mut self, mut cmds: UnboundedReceiver<VoiceCmd>) {
        let mut meta_tick = tokio::time::interval(Duration::from_secs(5));
        meta_tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        let mut tick = tokio::time::interval(Duration::from_millis(25));
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            // Só acorda para olhar a tecla quando precisa (em call + PTT).
            let need_tick = self.session.is_some() && self.ptt;
            let mute_due = self.mute_due;
            tokio::select! {
                _ = async { match mute_due { Some(t) => tokio::time::sleep_until(t.into()).await, None => std::future::pending().await } } => {
                    self.mute_due = None;
                    self.apply_mute();
                }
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
                _ = meta_tick.tick() => {
                    // reafirma o estado mudo/fone no perfil: se um envio falhou, os outros não ficam com o ícone errado
                    if self.session.is_some() {
                        self.publish_state();
                        // as sessões de áudio só existem depois que o som começa: marca de novo (sem ducking)
                        ducking::opt_out_async();
                    }
                }
                _ = async { if need_tick { tick.tick().await; } else { std::future::pending::<()>().await } } => {
                    let down = chord_down(self.ptt_vk);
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
            VoiceCmd::LeaveAndTell(done) => {
                self.leave().await;
                let _ = done.send(());
            }
            VoiceCmd::SetMuted(m) => {
                self.muted = m;
                self.apply_mute();
                self.publish_state();
            }
            VoiceCmd::SetForced { mic, deaf } => {
                self.forced_mic = mic;
                self.forced_deaf = deaf;
                self.apply_mute();
                self.apply_deafen();
                self.publish_state();
            }
            VoiceCmd::SetSilenced(map) => {
                if map == self.silenced {
                    return;
                }
                self.silenced = map;
                for id in self.remote_ids() {
                    self.apply_volume(&id);
                }
                self.emit_peers();
            }

            VoiceCmd::SetDeafened(d) => {
                self.deafened = d;
                self.apply_deafen();
                self.publish_state();
            }
            VoiceCmd::SetMicTest(t) => {
                self.testing = t;
                self.apply_mute();
                self.apply_deafen();
                self.publish_state();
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
            VoiceCmd::StartShare { source_id, monitor, quality, cursor, sound } => {
                self.share_sound = sound;
                if let Err(e) = self.start_share(source_id, monitor, quality, cursor).await {

                    self.emit(VoiceEvent::ShareStopped(Some(e)));
                }
            }
            VoiceCmd::StopShare => self.stop_share(None).await,
            VoiceCmd::SetShareVolume { peer, pct } => {
                self.share_volumes.insert(peer.clone(), pct.min(300));
                self.apply_volume(&peer);
            }
            VoiceCmd::SetMasterVolume(pct) => {
                self.master = pct.min(300);
                for id in self.remote_ids() {

                    self.apply_volume(&id);
                }
            }
            VoiceCmd::SetVolume { peer, pct } => {
                self.volumes.insert(peer.clone(), pct.min(300));
                self.apply_volume(&peer);
            }
            VoiceCmd::Watch(id) => self.start_watch(id),
            VoiceCmd::Unwatch => self.stop_watch(true),
            VoiceCmd::ShareEnded(why) => self.stop_share(Some(why)).await,
            VoiceCmd::StartCamera(dev) => {
                if let Err(e) = self.start_camera(&dev).await {
                    self.emit(VoiceEvent::CameraStopped(Some(e)));
                }
            }
            VoiceCmd::StopCamera => self.stop_camera(None).await,
            VoiceCmd::CameraEnded(why) => self.stop_camera(Some(why)).await,
        }
    }

    async fn start_share(&mut self, source_id: u64, monitor: bool, quality: ShareQuality, cursor: bool) -> Result<(), String> {
        let quality = quality.validate()?;
        // Já transmitindo com a mesma qualidade: só troca a fonte, sem derrubar a faixa
        // (quem assiste continua assistindo).
        if self.share.as_ref().is_some_and(|sh| sh.quality == quality) {
            return self.switch_share(source_id, monitor, quality, cursor).await;
        }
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
        let video = NativeVideoSource::new(VideoResolution { width: mw, height: mh }, false);
        let tx = self.self_tx.clone();
        let my_key = format!("{}#screen", s.room.local_participant().identity());
        let cap = Capture::start(source_id, monitor, quality, cursor, video.clone(), Some((my_key, self.events.clone())), None, move |why| {
            let _ = tx.send(VoiceCmd::ShareEnded(why));
        })?;
        let track = LocalVideoTrack::create_video_track("tela", RtcVideoSource::Native(video.clone()));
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
                    // fluidez primeiro: com pouca banda, baixa a resolução em vez de derrubar os quadros
                    // (o padrão de tela, "manter resolução", deixava a transmissão em ~2 quadros por segundo)
                    degradation_preference: Some(DegradationPreference::MaintainFramerate),
                    ..Default::default()
                },
            )
            .await;
        match publ {
            Ok(p) => {
                // Áudio só do programa compartilhado. Se falhar, a tela segue sem som.
                let audio = self.start_share_audio(source_id, monitor).await;
                self.share = Some(ShareState { video, quality, cap, sid: p.sid(), audio });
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

    async fn start_camera(&mut self, device: &str) -> Result<(), String> {
        if self.cam.is_some() {
            return Ok(());
        }
        let Some(s) = &self.session else { return Err("entre numa call para ligar a câmera".into()) };
        let video = NativeVideoSource::new(VideoResolution { width: 1280, height: 720 }, false);
        let my_id = s.room.local_participant().identity().to_string();
        let tx = self.self_tx.clone();
        let cap = camera::Camera::start(device, video.clone(), my_id, self.events.clone(), move |why| {
            let _ = tx.send(VoiceCmd::CameraEnded(why));
        })?;
        let track = LocalVideoTrack::create_video_track("camera", RtcVideoSource::Native(video));
        let publ = s
            .room
            .local_participant()
            .publish_track(
                LocalTrack::Video(track),
                TrackPublishOptions {
                    source: TrackSource::Camera,
                    video_encoding: Some(VideoEncoding { max_bitrate: 1_500_000, max_framerate: 30.0 }),
                    simulcast: false,
                    ..Default::default()
                },
            )
            .await;
        match publ {
            Ok(p) => {
                self.cam = Some(CamState { cap, sid: p.sid() });
                self.emit(VoiceEvent::CameraStarted);
                self.emit_peers();
                Ok(())
            }
            Err(e) => {
                cap.stop();
                Err(format!("publicar câmera: {e}"))
            }
        }
    }

    async fn stop_camera(&mut self, why: Option<String>) {
        let Some(c) = self.cam.take() else { return };
        c.cap.stop();
        if let Some(s) = &self.session {
            let id = s.room.local_participant().identity().to_string();
            viewer::drop_cam(&id);
            let _ = s.room.local_participant().unpublish_track(&c.sid).await;
        }
        self.emit(VoiceEvent::CameraStopped(why));
        self.emit_peers();
    }

    /// Troca a janela/tela que estou transmitindo sem parar a transmissão.
    async fn switch_share(&mut self, source_id: u64, monitor: bool, quality: ShareQuality, cursor: bool) -> Result<(), String> {
        let Some(mut sh) = self.share.take() else { return Err("não estou transmitindo".into()) };
        let tx = self.self_tx.clone();
        let my_key = self.session.as_ref().map(|s| format!("{}#screen", s.room.local_participant().identity()));
        let new_cap = match Capture::start(source_id, monitor, quality, cursor, sh.video.clone(), my_key.map(|k| (k, self.events.clone())), None, move |why| {
            let _ = tx.send(VoiceCmd::ShareEnded(why));
        }) {
            Ok(c) => c,
            Err(e) => {
                // A transmissão antiga continua como estava.
                self.share = Some(sh);
                return Err(e);
            }
        };
        std::mem::replace(&mut sh.cap, new_cap).stop();
        if let Some(mut a) = sh.audio.take() {
            a.task.abort();
            if let Some(pa) = a.pa.take() {
                pa.stop();
            }
            if let Some(s) = &self.session {
                let _ = s.room.local_participant().unpublish_track(&a.sid).await;
            }
        }
        sh.audio = self.start_share_audio(source_id, monitor).await;
        self.share = Some(sh);
        self.emit(VoiceEvent::ShareStarted);
        self.emit_peers();
        Ok(())
    }

    /// Captura e publica o áudio do programa compartilhado (janela: só ele; tela: tudo menos o Novinho).
    async fn start_share_audio(&self, source_id: u64, monitor: bool) -> Option<ShareAudio> {
        let s = self.session.as_ref()?;
        if !self.share_sound {
            return None;
        }
        let pid = if monitor { None } else { Some(proc_audio::window_pid(source_id)?) };
        share_audio(&s.room, pid, monitor).await
    }

    /// Assina a faixa de tela de `id` (cancela a anterior). O leitor de quadros nasce em `TrackSubscribed`.
    fn start_watch(&mut self, id: String) {
        self.stop_watch(false);
        let found = self.session.as_ref().and_then(|s| {
            s.room.remote_participants().values().find(|p| p.identity().to_string() == id).and_then(|p| {
                p.track_publications().values().find(|t| t.source() == TrackSource::Screenshare).cloned()
            })
        });
        let audio_pub = self.session.as_ref().and_then(|s| {
            s.room.remote_participants().values().find(|p| p.identity().to_string() == id).and_then(|p| {
                p.track_publications().values().find(|t| t.source() == TrackSource::ScreenshareAudio).cloned()
            })
        });
        match found {
            Some(publ) => {
                // a faixa pode já ter chegado (entrei com a transmissão no ar, ou estou voltando a assistir)
                let here = publ.track();
                receive(&publ, true);
                if let (Some(a), false) = (audio_pub, self.deaf()) {
                    receive(&a, true);
                }
                self.tell_watching(&id, true);
                self.apply_volume(&id);
                let task = match here {
                    Some(RemoteTrack::Video(v)) => {
                        let _ = self.events.send(VoiceEvent::Watching { peer: id.clone(), ok: true });
                        Some(viewer::spawn_reader(v, self.events.clone()))
                    }
                    _ => None,
                };
                self.watch = Some((id, task));
            }
            None => self.emit(VoiceEvent::Watching { peer: id, ok: false }),
        }
    }

    /// Para de assistir: aborta a leitura, cancela a assinatura e limpa o quadro.
    fn stop_watch(&mut self, notify: bool) {
        let Some((id, task)) = self.watch.take() else { return };
        if let Some(t) = task {
            t.abort();
        }
        self.tell_watching(&id, false);
        if let Some(s) = &self.session {
            for p in s.room.remote_participants().values() {
                if p.identity().to_string() == id {
                    for t in p.track_publications().values() {
                        if is_share(t.source()) {
                            receive(t, false);
                        }
                    }
                }
            }
        }
        viewer::clear_frame();
        if notify {
            self.emit(VoiceEvent::Watching { peer: id, ok: false });
        }
    }

    async fn stop_share(&mut self, why: Option<String>) {
        let Some(sh) = self.share.take() else { return };
        self.watchers.clear();
        let audio_sid = sh.audio.as_ref().map(|a| a.sid.clone());
        let sid = sh.sid.clone();
        viewer::set_self_view(false);
        sh.stop();
        if let Some(s) = &self.session {
            viewer::drop_cam(&format!("{}#screen", s.room.local_participant().identity()));
            let _ = s.room.local_participant().unpublish_track(&sid).await;
            if let Some(a) = audio_sid {
                let _ = s.room.local_participant().unpublish_track(&a).await;
            }
        }
        self.emit(VoiceEvent::CamFrames);
        self.emit(VoiceEvent::ShareStopped(why));
        self.emit_peers();
    }

    async fn join(&mut self, url: &str, token: &str) -> Result<(), String> {
        let audio = PlatformAudio::new().map_err(|e| format!("áudio: {e}"))?;
        // Lista e escolhe os dispositivos ANTES de conectar: depois de conectar, em alguns PCs, o
        // pedido da lista de microfones ao Windows não volta e a call fica presa em "Conectando".
        // Seleciona explicitamente os dispositivos padrão (índice 0 = padrão do Windows).
        let n_rec = audio.recording_devices().count();
        let n_play = audio.playout_devices().count();
        // sem microfone a pessoa entra só para ouvir (e assistir), marcada como sem microfone
        let no_mic = n_rec == 0;
        if !no_mic {
            apply_devices(&audio, &self.mic, &self.speaker);
        }
        // sem resposta do servidor de voz em 15 s: desiste (senão a call fica presa em "Conectando" e nem dá para sair)
        let (room, rx) = tokio::time::timeout(Duration::from_secs(15), Room::connect(url, token, RoomOptions::default()))
            .await
            .map_err(|_| "Não foi possível conectar à call: o servidor de voz não respondeu.".to_string())?
            .map_err(|e| format!("conexão de voz: {e}"))?;
        let track = LocalAudioTrack::create_audio_track("mic", audio.rtc_source());
        // Com o AEC embutido do Windows, a captura só inicia depois que a reprodução está
        // ativa, e o WebRTC só liga a reprodução quando chega áudio remoto. Sozinho na sala
        // ninguém ouve você, então tentamos de novo quando alguém entra (try_start_recording).
        // sem microfone, `recording = true` evita ficar tentando abrir um que não existe
        let recording = no_mic || audio.start_recording().is_ok();
        if !no_mic {
            room.local_participant()
                .publish_track(
                    LocalTrack::Audio(track.clone()),
                    TrackPublishOptions { source: TrackSource::Microphone, ..Default::default() },
                )
                .await
                .map_err(|e| format!("publicar microfone: {e}"))?;
        }
        self.session = Some(Session { room, track, audio, rx, speaking: HashSet::new(), recording, no_mic });
        self.emit(VoiceEvent::Devices { mic: !no_mic, speaker: n_play > 0 });
        self.applied_mute = None;
        self.mute_sent = None;
        self.mute_due = None;
        self.apply_mute();
        self.apply_deafen();
        self.watchers.clear();
        self.publish_state();
        self.emit(VoiceEvent::Joined);
        self.emit_peers();
        Ok(())
    }

    /// Fecha a sessão atual, se houver. Devolve se havia uma.
    async fn close_session(&mut self) -> bool {
        self.stop_watch(true);
        if let Some(c) = self.cam.take() {

            c.cap.stop();
            self.emit(VoiceEvent::CameraStopped(None));
        }
        for (_, t) in self.cam_readers.drain() {
            t.abort();
        }
        viewer::clear_cams();
        if let Some(sh) = self.share.take() {
            sh.stop();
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
        // o mudo do moderador só acaba quando a pessoa sai da call (trocar de canal não livra)
        self.forced_mic = false;
        self.forced_deaf = false;
        self.silenced.clear();
        if self.close_session().await {

            self.emit(VoiceEvent::Left);
        }
    }

    /// Publica no perfil da sala se estou com mic ("m") e/ou fone ("d") mudo, para os outros verem.
    fn publish_state(&self) {
        let Some(s) = &self.session else { return };
        let lp = s.room.local_participant();
        let muted = self.muted || self.testing || self.forced_mic || self.deaf() || s.no_mic;
        let meta = format!("{}{}", if muted { "m" } else { "" }, if self.deaf() { "d" } else { "" });
        let meta = format!("{meta}{}{}", if self.forced_mic { "M" } else { "" }, if self.forced_deaf { "D" } else { "" });

        *self.meta_latest.lock().unwrap() = meta;
        let (latest, gate) = (self.meta_latest.clone(), self.meta_gate.clone());
        tokio::spawn(async move {
            // um envio por vez, sempre com o valor mais novo (não importa a ordem em que as tarefas rodam)
            let _g = gate.lock().await;
            let meta = latest.lock().unwrap().clone();
            for _ in 0..3 {
                if lp.set_metadata(meta.clone()).await.is_ok() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(400)).await;
            }
        });
        self.emit_peers();
    }

    /// Avisa quem estou assistindo ("1") ou que parei ("0"), para ele ouvir o aviso sonoro.
    fn tell_watching(&self, id: &str, on: bool) {
        let Some(s) = &self.session else { return };
        let lp = s.room.local_participant();
        let packet = DataPacket {
            payload: vec![if on { b'1' } else { b'0' }],
            topic: Some("watch".into()),
            reliable: true,
            destination_identities: vec![ParticipantIdentity(id.to_string())],
        };
        tokio::spawn(async move {
            let _ = lp.publish_data(packet).await;
        });
    }

    /// Fone mudo de fato (botão ou teste de microfone).
    fn deaf(&self) -> bool {
        self.deafened || self.testing || self.forced_deaf
    }

    fn should_mute(&self) -> bool {
        // o mudo do moderador manda em qualquer botão, atalho ou push-to-talk
        self.muted || self.testing || self.forced_mic || self.forced_deaf || (self.ptt && !self.ptt_down)
    }

    fn remote_ids(&self) -> Vec<String> {
        match &self.session {
            Some(s) => s.room.remote_participants().values().map(|p| p.identity().to_string()).collect(),
            None => Vec::new(),
        }
    }

    fn apply_mute(&mut self) {
        let want = self.should_mute();
        let Some(session) = &self.session else { return };
        if self.applied_mute == Some(want) {
            // voltou atrás antes de o aviso sair: o som volta ao que já estava combinado
            if self.mute_due.take().is_some() {
                session.track.rtc_track().set_enabled(!want);
            }
            return;
        }
        let now = std::time::Instant::now();
        if let Some(wait) = mute_wait(self.mute_sent, now) {
            // o som muda na hora; só o aviso ao servidor espera
            session.track.rtc_track().set_enabled(!want);
            self.mute_due = Some(now + wait);
            return;
        }
        if want {
            session.track.mute();
        } else {
            session.track.unmute();
        }
        self.applied_mute = Some(want);
        self.mute_sent = Some(now);
        self.mute_due = None;
    }

    fn apply_deafen(&self) {
        if let Some(s) = &self.session {
            for p in s.room.remote_participants().values() {
                for publ in p.track_publications().values() {
                    // Vídeo de tela só é assinado ao clicar em Assistir.
                    if !is_share(publ.source()) {
                        receive(publ, !self.deaf());
                    } else if publ.source() == TrackSource::ScreenshareAudio {
                        // Som da transmissão: só de quem estamos assistindo, e mudo se ensurdecido.
                        let watched = self.watch.as_ref().is_some_and(|(id, _)| *id == p.identity().to_string());
                        receive(publ, watched && !self.deaf());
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

    /// Aplica o volume pessoal (se houver) nas faixas de áudio já assinadas de `peer`.
    fn apply_volume(&self, peer: &str) {
        let Some(s) = &self.session else { return };
        let parts = s.room.remote_participants();
        let Some(p) = parts.values().find(|p| p.identity().to_string() == peer) else {
            return;
        };
        for t in p.track_publications().values() {
            if let Some(RemoteTrack::Audio(a)) = t.track() {
                // O som da transmissão tem volume próprio; a voz usa o volume pessoal da pessoa.
                let map = if t.source() == TrackSource::ScreenshareAudio { &self.share_volumes } else { &self.volumes };
                // volume pessoal (padrão 100 %) x volume geral; a libwebrtc aceita de 0.0 a 10.0
                let silenced = t.source() == TrackSource::Microphone
                    && self.silenced.get(peer).is_some_and(|(mic, deaf)| *mic || *deaf);
                let personal = if silenced { 0.0 } else { map.get(peer).copied().unwrap_or(100) as f64 };

                a.rtc_track().set_volume((personal / 100.0) * (self.master as f64 / 100.0));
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
            camera: self.cam.is_some(),
            muted: self.muted || self.forced_mic || self.deaf() || s.no_mic,
            deafened: self.deaf(),

            forced: self.forced_mic || self.forced_deaf,
        }];
        for p in s.room.remote_participants().values() {
            let id = p.identity().to_string();
            let sharing = p
                .track_publications()
                .values()
                .any(|t| t.source() == TrackSource::Screenshare);
            let camera = p.track_publications().values().any(|t| t.source() == TrackSource::Camera);
            let meta = p.metadata();
            let server = self.silenced.get(&id).copied().unwrap_or_default();
            // quem está silenciado pelo moderador não é ouvido: também não aparece "falando"
            let speaking = s.speaking.contains(&id) && !(server.0 || server.1);
            let mic_off = p.track_publications().values().any(|t| t.source() == TrackSource::Microphone && t.is_muted());
            let (muted, deafened, forced) = remote_state(&meta, mic_off, speaking, server);
            peers.push(Peer { speaking, id, name: p.name(), local: false, sharing, camera, muted, deafened, forced });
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
            RoomEvent::ParticipantConnected(p) => {
                // Quem já entra transmitindo: não baixa o vídeo sem o usuário pedir.
                for t in p.track_publications().values() {
                    if is_share(t.source()) {
                        t.set_subscribed(false);
                    }
                }
                self.emit(VoiceEvent::Cue(Cue::PeerJoined));
                self.emit_peers();
                // Quem entra precisa saber como estou (mudo / fone).
                self.publish_state();
            }
            RoomEvent::ParticipantDisconnected(p) => {
                let id = p.identity().to_string();
                if let Some(t) = self.cam_readers.remove(&id) {
                    t.abort();
                }
                viewer::drop_cam(&id);
                self.emit(VoiceEvent::CamFrames);
                if self.watch.as_ref().is_some_and(|(w, _)| *w == id) {
                    self.stop_watch(true);
                }
                if self.watchers.remove(&id) {
                    self.emit(VoiceEvent::Cue(Cue::WatcherLeft));
                }
                self.emit(VoiceEvent::Cue(Cue::PeerLeft));
                self.emit_peers();
            }
            RoomEvent::ParticipantMetadataChanged { .. } => self.emit_peers(),
            // a faixa do microfone abriu/fechou: é o estado de verdade do ícone de mudo
            RoomEvent::TrackMuted { .. } | RoomEvent::TrackUnmuted { .. } => self.emit_peers(),

            RoomEvent::DataReceived { payload, topic, participant: Some(p), .. } if topic.as_deref() == Some("watch") => {
                // Só vale se eu estiver transmitindo.
                let id = p.identity().to_string();
                if payload.first() == Some(&b'1') {
                    if self.share.is_some() && self.watchers.insert(id) {
                        self.emit(VoiceEvent::Cue(Cue::WatcherJoined));
                    }
                } else if self.watchers.remove(&id) {
                    self.emit(VoiceEvent::Cue(Cue::WatcherLeft));
                }
            }
            RoomEvent::TrackUnsubscribed { publication, participant, .. } if publication.source() == TrackSource::Camera => {
                let id = participant.identity().to_string();
                if let Some(t) = self.cam_readers.remove(&id) {
                    t.abort();
                }
                viewer::drop_cam(&id);
                self.emit(VoiceEvent::CamFrames);
                self.emit_peers();
            }
            RoomEvent::TrackPublished { publication, .. } if publication.source() == TrackSource::Camera => self.emit_peers(),
            RoomEvent::TrackUnpublished { participant, publication } if publication.source() == TrackSource::Camera => {
                let id = participant.identity().to_string();
                if let Some(t) = self.cam_readers.remove(&id) {
                    t.abort();
                }
                viewer::drop_cam(&id);
                self.emit(VoiceEvent::CamFrames);
                self.emit_peers();
            }
            RoomEvent::TrackUnpublished { participant, publication } => {
                if publication.source() == TrackSource::Screenshare {
                    if self.watch.as_ref().is_some_and(|(id, _)| *id == participant.identity().to_string()) {
                        self.stop_watch(true);
                    }
                    self.emit_peers();
                }
            }
            // Transmissão que chegou sem eu estar assistindo (já estava no ar quando entrei): fica pausada.
            RoomEvent::TrackSubscribed { publication, participant, .. }
                if is_share(publication.source())
                    && !self.watch.as_ref().is_some_and(|(id, _)| *id == participant.identity().to_string()) =>
            {
                receive(&publication, false);
            }
            RoomEvent::TrackSubscribed { track, publication, participant } => match track {
                RemoteTrack::Video(v) if publication.source() == TrackSource::Camera => {
                    let id = participant.identity().to_string();
                    if let Some(old) = self.cam_readers.remove(&id) {
                        old.abort();
                    }
                    self.cam_readers.insert(id.clone(), viewer::spawn_cam_reader(id, v, self.events.clone()));
                    self.emit_peers();
                }
                RemoteTrack::Video(v) if publication.source() == TrackSource::Screenshare => {
                    let id = participant.identity().to_string();
                    if let Some((wid, task)) = self.watch.as_mut() {
                        if *wid == id && task.is_none() {
                            *task = Some(viewer::spawn_reader(v, self.events.clone()));
                            let _ = self.events.send(VoiceEvent::Watching { peer: id, ok: true });
                        }
                    }
                }
                // Áudio remoto chegando = reprodução ligada = podemos capturar.
                _ => {
                    if self.deaf() && publication.kind() == TrackKind::Audio {
                        receive(&publication, false);
                    }
                    self.apply_volume(&participant.identity().to_string());
                    ducking::opt_out_async();
                    self.try_start_recording()
                }
            },
            RoomEvent::TrackPublished { publication, participant } => {
                if is_share(publication.source()) {
                    // Vídeo e som da tela só vêm sob demanda (Assistir).
                    let watched = self.watch.as_ref().is_some_and(|(id, _)| *id == participant.identity().to_string());
                    // O som chega um instante depois do vídeo: se já estou assistindo, assino.
                    publication.set_subscribed(watched && !self.deaf() && publication.source() == TrackSource::ScreenshareAudio);
                    if publication.source() == TrackSource::Screenshare {
                        self.emit_peers();
                    }
                } else if self.deaf() {
                    // Quem entra depois de ensurdecermos não deve ser ouvido.
                    publication.set_subscribed(false);
                }
            }
            RoomEvent::Disconnected { .. } => self.leave().await,
            _ => {}
        }
    }
}

#[cfg(test)]
mod mute_state_tests {
    use super::remote_state;

    const LIVRE: (bool, bool) = (false, false);

    #[test]
    fn stale_profile_never_shows_a_live_microphone_as_muted() {
        // perfil preso em "mudo" mas a faixa do microfone está aberta: não está mudo, falando ou calado
        assert_eq!(remote_state("m", false, false, LIVRE), (false, false, false));
        assert_eq!(remote_state("md", false, false, LIVRE), (false, false, false));
        assert_eq!(remote_state("mM", false, false, LIVRE), (false, false, false));
    }

    #[test]
    fn real_mute_and_deafen_are_shown() {
        assert_eq!(remote_state("m", true, false, LIVRE), (true, false, false));
        assert_eq!(remote_state("md", true, false, LIVRE), (true, true, false));
        // push-to-talk solto: faixa fechada, mas a pessoa não se mutou
        assert_eq!(remote_state("", true, false, LIVRE), (false, false, false));
    }

    #[test]
    fn moderator_mute_comes_from_the_server_list() {
        assert_eq!(remote_state("", false, true, (true, false)), (true, false, true));
        assert_eq!(remote_state("", false, false, (false, true)), (true, true, true));
    }
}

#[cfg(test)]
mod mute_tests {
    use super::*;

    #[test]
    fn mutar_e_desmutar_rapido_espera_o_aviso_anterior_sair() {
        let now = std::time::Instant::now();
        // primeira vez: vai na hora
        assert_eq!(mute_wait(None, now), None);
        // logo depois de um aviso: espera o resto do intervalo
        assert_eq!(mute_wait(Some(now), now + Duration::from_millis(100)), Some(MUTE_GAP - Duration::from_millis(100)));
        // passado o intervalo: vai na hora
        assert_eq!(mute_wait(Some(now), now + MUTE_GAP), None);
    }
}
