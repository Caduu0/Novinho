//! Lado espectador: recebe a faixa de tela e guarda só o quadro mais recente (RGBA).

use std::{
    collections::HashMap,
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        Mutex,
    },
    time::{Duration, Instant},
};

use futures_util::StreamExt;
use livekit::webrtc::{
    native::yuv_helper,
    video_frame::{I420Buffer, VideoBuffer},
    video_stream::native::NativeVideoStream,
};
use livekit::track::RemoteVideoTrack;
use tokio::task::JoinHandle;

use crate::VoiceEvent;

pub struct VideoFrameRgba {
    pub width: u32,
    pub height: u32,
    /// RGBA, 4 bytes por pixel, sem folga de linha.
    pub data: Vec<u8>,
}

static SLOT: Mutex<Option<VideoFrameRgba>> = Mutex::new(None);

/// Pega (e esvazia) o último quadro recebido.
pub fn take_frame() -> Option<VideoFrameRgba> {
    SLOT.lock().ok()?.take()
}

pub fn clear_frame() {
    if let Ok(mut s) = SLOT.lock() {
        *s = None;
    }
}

/// Lê a faixa até ela acabar. Só avisa a UI (`FrameReady`) quando o slot estava vazio:
/// quadros atrasados são sobrescritos, nunca enfileirados.
pub fn spawn_reader(track: RemoteVideoTrack, events: Sender<VoiceEvent>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut stream = NativeVideoStream::new(track.rtc_track());
        while let Some(frame) = stream.next().await {
            let buf = frame.buffer.to_i420();
            let (w, h) = (buf.width(), buf.height());
            if w == 0 || h == 0 {
                continue;
            }
            let mut data = vec![0u8; (w * h * 4) as usize];
            // "ABGR" da libyuv = bytes R,G,B,A na memória (o que o Slint espera).
            let (sy, su, sv) = buf.strides();
            let (y, u, v) = buf.data();
            yuv_helper::i420_to_abgr(y, sy, u, su, v, sv, &mut data, w * 4, w as i32, h as i32);
            let was_empty = match SLOT.lock() {
                Ok(mut s) => {
                    let e = s.is_none();
                    *s = Some(VideoFrameRgba { width: w, height: h, data });
                    e
                }
                Err(_) => false,
            };
            if was_empty && events.send(VoiceEvent::FrameReady).is_err() {
                break;
            }
        }
    })
}

// ---- câmeras: um quadro mais recente por pessoa (id = identidade no LiveKit) ----

static CAMS: Mutex<Option<HashMap<String, VideoFrameRgba>>> = Mutex::new(None);
static CAM_PENDING: AtomicBool = AtomicBool::new(false);

/// Câmera aberta em tela cheia (id no LiveKit; "" = nenhuma): só ela vem sem reduzir.
static WIDE_CAM: Mutex<String> = Mutex::new(String::new());

pub fn set_wide_cam(id: &str) {
    if let Ok(mut w) = WIDE_CAM.lock() {
        *w = id.to_string();
    }
}

/// Guarda o quadro da câmera de `id` (reduzido a no máximo 480 de largura, ou 1280 em tela cheia) e avisa a UI.
pub fn store_cam(id: &str, buf: &mut I420Buffer, events: &Sender<VoiceEvent>) {
    let wide = WIDE_CAM.lock().is_ok_and(|w| *w == id);
    store_scaled(id, buf, events, if wide { 1280 } else { 480 });
}

/// Como `store_cam`, mas com largura máxima própria (a prévia da minha tela usa mais, para eu ver a qualidade).
pub fn store_scaled(id: &str, buf: &mut I420Buffer, events: &Sender<VoiceEvent>, max_w: u32) {
    let (mut w, mut h) = (buf.width(), buf.height());
    if w == 0 || h == 0 {
        return;
    }
    let scaled;
    let buf: &I420Buffer = if w > max_w {
        let nw = max_w;
        let nh = ((h as u64 * nw as u64 / w as u64) as u32).max(2) & !1;
        scaled = buf.scale(nw as i32, nh as i32);
        (w, h) = (nw, nh);
        &scaled
    } else {
        &*buf
    };
    let mut data = vec![0u8; (w * h * 4) as usize];
    let (sy, su, sv) = buf.strides();
    let (y, u, v) = buf.data();
    yuv_helper::i420_to_abgr(y, sy, u, su, v, sv, &mut data, w * 4, w as i32, h as i32);
    if let Ok(mut m) = CAMS.lock() {
        m.get_or_insert_with(HashMap::new).insert(id.to_string(), VideoFrameRgba { width: w, height: h, data });
    }
    if !CAM_PENDING.swap(true, Ordering::SeqCst) {
        let _ = events.send(VoiceEvent::CamFrames);
    }
}

/// Pega (e esvazia) os quadros novos de câmera.
pub fn take_cam_frames() -> Vec<(String, VideoFrameRgba)> {
    CAM_PENDING.store(false, Ordering::SeqCst);
    CAMS.lock().ok().and_then(|mut m| m.as_mut().map(|m| m.drain().collect())).unwrap_or_default()
}

/// Esquece a câmera de `id` (desligou ou saiu).
pub fn drop_cam(id: &str) {
    if let Ok(mut m) = CAMS.lock() {
        if let Some(m) = m.as_mut() {
            m.remove(id);
        }
    }
}

pub fn clear_cams() {
    if let Ok(mut m) = CAMS.lock() {
        *m = None;
    }
}

/// Lê a câmera de outra pessoa (no máximo ~20 quadros por segundo para a interface).
pub fn spawn_cam_reader(id: String, track: RemoteVideoTrack, events: Sender<VoiceEvent>) -> JoinHandle<()> {
    tokio::spawn(async move {
        let mut stream = NativeVideoStream::new(track.rtc_track());
        let mut last = Instant::now() - Duration::from_secs(1);
        while let Some(frame) = stream.next().await {
            if last.elapsed() < Duration::from_millis(50) {
                continue;
            }
            last = Instant::now();
            let mut buf = frame.buffer.to_i420();
            store_cam(&id, &mut buf, &events);
        }
    })
}

// ---- ver a minha própria transmissão (igual a assistir outra pessoa; só quando eu peço) ----

static SELF_VIEW: AtomicBool = AtomicBool::new(false);

/// Liga/desliga a visão da minha própria transmissão. Desligada, nenhum quadro é convertido (custo zero).
pub fn set_self_view(on: bool) {
    SELF_VIEW.store(on, Ordering::SeqCst);
    if !on {
        clear_frame();
    }
}

pub fn self_view() -> bool {
    SELF_VIEW.load(Ordering::Relaxed)
}

/// Guarda o quadro que estou transmitindo (já no tamanho e na taxa escolhidos) para a interface mostrar.
pub fn store_slot(buf: &I420Buffer, events: &Sender<VoiceEvent>) {
    let (w, h) = (buf.width(), buf.height());
    if w == 0 || h == 0 {
        return;
    }
    let mut data = vec![0u8; (w * h * 4) as usize];
    let (sy, su, sv) = buf.strides();
    let (y, u, v) = buf.data();
    yuv_helper::i420_to_abgr(y, sy, u, su, v, sv, &mut data, w * 4, w as i32, h as i32);
    let was_empty = match SLOT.lock() {
        Ok(mut s) => {
            let e = s.is_none();
            *s = Some(VideoFrameRgba { width: w, height: h, data });
            e
        }
        Err(_) => false,
    };
    if was_empty {
        let _ = events.send(VoiceEvent::FrameReady);
    }
}
