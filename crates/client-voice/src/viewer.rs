//! Lado espectador: recebe a faixa de tela e guarda só o quadro mais recente (RGBA).

use std::sync::{
    mpsc::Sender,
    Mutex,
};

use futures_util::StreamExt;
use livekit::webrtc::{
    native::yuv_helper,
    video_frame::VideoBuffer,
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
