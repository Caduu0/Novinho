//! Acesso remoto: sala do LiveKit só dos dois PCs, separada da call. Quem é controlado publica a
//! tela (e o som); quem controla assiste; os comandos vão pelo canal de dados. O que cada byte
//! quer dizer é assunto de quem usa este módulo.

use std::{
    sync::{mpsc::Sender, Arc, Mutex},
    thread,
    time::Duration,
};

use futures_util::StreamExt;
use livekit::{
    options::{DegradationPreference, VideoCodec, VideoEncoding},
    prelude::*,
    track::{LocalTrack, LocalVideoTrack, RemoteVideoTrack, TrackSource},
    webrtc::{
        native::yuv_helper,
        video_frame::VideoBuffer,
        video_source::{native::NativeVideoSource, RtcVideoSource, VideoResolution},
        video_stream::native::NativeVideoStream,
    },
    PlatformAudio, Room, RoomEvent, RoomOptions,
};
use tokio::sync::mpsc::{unbounded_channel, UnboundedReceiver, UnboundedSender};

use crate::capture::{Capture, ScreenRect};
use crate::screen::{Res, ShareQuality};
use crate::VideoFrameRgba;

/// Quanto espero o outro lado entrar na sala.
const PEER_WAIT: Duration = Duration::from_secs(30);
const TOPIC: &str = "rc";

pub enum RemoteEvent {
    /// O outro lado entrou.
    PeerJoined,
    /// Um comando ou aviso do outro lado.
    Data(Vec<u8>),
    /// Há quadro novo em `take_frame`.
    Frame,
    /// Acabou (com o motivo, se não fui eu que encerrei).
    Closed(Option<String>),
}

enum Cmd {
    Send(Vec<u8>, bool),
    Screen(u64),
}

/// Soltar este valor encerra a conexão.
pub struct RemoteHandle {
    tx: UnboundedSender<Cmd>,
    rect: ScreenRect,
}

impl RemoteHandle {
    /// `reliable: false` só para o que pode se perder (posição do mouse).
    pub fn send(&self, data: Vec<u8>, reliable: bool) {
        let _ = self.tx.send(Cmd::Send(data, reliable));
    }

    /// Passa a mostrar outra tela (só quem é controlado).
    pub fn screen(&self, id: u64) {
        let _ = self.tx.send(Cmd::Screen(id));
    }

    /// Onde está, na área de trabalho, a tela que está sendo mostrada: (x, y, largura, altura).
    pub fn rect(&self) -> (i32, i32, i32, i32) {
        *self.rect.lock().unwrap()
    }
}

static FRAME: Mutex<Option<VideoFrameRgba>> = Mutex::new(None);

/// Pega (e esvazia) o último quadro da tela do outro PC.
pub fn take_frame() -> Option<VideoFrameRgba> {
    FRAME.lock().ok()?.take()
}

/// `Some((tela, som))` = sou o controlado.
fn start(url: String, token: String, host: Option<(u64, bool)>, events: Sender<RemoteEvent>) -> RemoteHandle {
    let (tx, rx) = unbounded_channel();
    let rect: ScreenRect = Arc::new(Mutex::new((0, 0, 0, 0)));
    let (rect2, tx2) = (rect.clone(), tx.downgrade());
    let _ = thread::Builder::new().name("novinho-remoto".into()).spawn(move || {
        let rt = match tokio::runtime::Builder::new_multi_thread().worker_threads(2).enable_all().build() {
            Ok(rt) => rt,
            Err(e) => {
                let _ = events.send(RemoteEvent::Closed(Some(e.to_string())));
                return;
            }
        };
        let why = rt.block_on(run(&url, &token, host, &events, rx, tx2, rect2));
        if let Ok(mut f) = FRAME.lock() {
            *f = None;
        }
        let _ = events.send(RemoteEvent::Closed(why));
    });
    RemoteHandle { tx, rect }
}

pub fn host(url: String, token: String, screen: u64, sound: bool, events: Sender<RemoteEvent>) -> RemoteHandle {
    start(url, token, Some((screen, sound)), events)
}

pub fn view(url: String, token: String, events: Sender<RemoteEvent>) -> RemoteHandle {
    start(url, token, None, events)
}

const QUALITY: ShareQuality = ShareQuality { res: Res::P1080, fps: 60 };
/// Acesso remoto é só entre os dois: mais banda que a transmissão da call, para o texto ficar nítido.
const BITRATE: u64 = 15_000_000;

async fn run(
    url: &str,
    token: &str,
    host: Option<(u64, bool)>,
    events: &Sender<RemoteEvent>,
    mut rx: UnboundedReceiver<Cmd>,
    tx: tokio::sync::mpsc::WeakUnboundedSender<Cmd>,
    rect: ScreenRect,
) -> Option<String> {
    // quem controla precisa do motor de áudio do Windows para ouvir
    let _audio = if host.is_none() { PlatformAudio::new().ok() } else { None };
    let (room, mut room_rx) = match Room::connect(url, token, RoomOptions::default()).await {
        Ok(v) => v,
        Err(e) => return Some(format!("não consegui conectar: {e}")),
    };

    // captura a tela escolhida, alimentando sempre a mesma faixa
    let video = NativeVideoSource::new(VideoResolution { width: 1920, height: 1080 }, false);
    let capture = |screen: u64| {
        let tx = tx.clone();
        Capture::start(screen, true, QUALITY, true, video.clone(), None, Some(rect.clone()), move |_| {
            // tela de confirmação do Windows ou monitor desligado: tenta de novo daqui a pouco
            thread::sleep(Duration::from_secs(1));
            if let Some(tx) = tx.upgrade() {
                let _ = tx.send(Cmd::Screen(screen));
            }
        })
    };
    let mut cap: Option<Capture> = None;
    let mut sound = None;
    if let Some((screen, with_sound)) = host {
        cap = match capture(screen) {
            Ok(c) => Some(c),
            Err(e) => return Some(e),
        };
        let track = LocalVideoTrack::create_video_track("tela", RtcVideoSource::Native(video.clone()));
        let options = TrackPublishOptions {
            source: TrackSource::Screenshare,
            // H.264 usa a placa de vídeo quando dá (menos atraso); sem ela o motor escolhe outro
            video_codec: VideoCodec::H264,
            video_encoding: Some(VideoEncoding { max_bitrate: BITRATE, max_framerate: QUALITY.fps as f64 }),
            simulcast: false,
            degradation_preference: Some(DegradationPreference::MaintainFramerate),
            ..Default::default()
        };
        if let Err(e) = room.local_participant().publish_track(LocalTrack::Video(track), options).await {
            return Some(format!("não consegui enviar a tela: {e}"));
        }
        if with_sound {
            sound = crate::share_audio(&room, None, true).await;
        }
    }

    let mut joined = !room.remote_participants().is_empty();
    if joined {
        let _ = events.send(RemoteEvent::PeerJoined);
    }
    let mut reader: Option<tokio::task::JoinHandle<()>> = None;
    let deadline = tokio::time::sleep(PEER_WAIT);
    tokio::pin!(deadline);
    let why = loop {
        tokio::select! {
            cmd = rx.recv() => match cmd {
                // o dono do valor soltou: encerrei eu
                None => break None,
                Some(Cmd::Send(payload, reliable)) => {
                    let packet = DataPacket { payload, topic: Some(TOPIC.into()), reliable, destination_identities: Vec::new() };
                    let _ = room.local_participant().publish_data(packet).await;
                }
                Some(Cmd::Screen(screen)) => {
                    if host.is_some() {
                        if let Ok(new) = capture(screen) {
                            if let Some(old) = cap.replace(new) {
                                old.stop();
                            }
                        }
                    }
                }
            },
            ev = room_rx.recv() => match ev {
                None | Some(RoomEvent::Disconnected { .. }) => break Some("a conexão caiu".to_string()),
                Some(RoomEvent::ParticipantConnected(_)) => {
                    joined = true;
                    let _ = events.send(RemoteEvent::PeerJoined);
                }
                Some(RoomEvent::ParticipantDisconnected(_)) => break Some("o outro lado encerrou".to_string()),
                Some(RoomEvent::DataReceived { payload, topic, .. }) if topic.as_deref() == Some(TOPIC) => {
                    let _ = events.send(RemoteEvent::Data(payload.to_vec()));
                }
                Some(RoomEvent::TrackSubscribed { track: RemoteTrack::Video(v), .. }) if host.is_none() => {
                    if let Some(old) = reader.replace(read_frames(v, events.clone())) {
                        old.abort();
                    }
                }
                _ => {}
            },
            _ = &mut deadline, if !joined => break Some("o outro lado não apareceu".to_string()),
        }
    };
    if let Some(r) = reader {
        r.abort();
    }
    if let Some(c) = cap {
        c.stop();
    }
    if let Some(s) = sound {
        s.stop();
    }
    let _ = room.close().await;
    why
}

fn read_frames(track: RemoteVideoTrack, events: Sender<RemoteEvent>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let mut stream = NativeVideoStream::new(track.rtc_track());
        while let Some(frame) = stream.next().await {
            let buf = frame.buffer.to_i420();
            let (w, h) = (buf.width(), buf.height());
            if w == 0 || h == 0 {
                continue;
            }
            let mut data = vec![0u8; (w * h * 4) as usize];
            let (sy, su, sv) = buf.strides();
            let (y, u, v) = buf.data();
            yuv_helper::i420_to_abgr(y, sy, u, su, v, sv, &mut data, w * 4, w as i32, h as i32);
            let was_empty = match FRAME.lock() {
                Ok(mut s) => s.replace(VideoFrameRgba { width: w, height: h, data }).is_none(),
                Err(_) => false,
            };
            if was_empty && events.send(RemoteEvent::Frame).is_err() {
                break;
            }
        }
    })
}
