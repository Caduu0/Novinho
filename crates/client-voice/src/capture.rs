//! Captura de janela/monitor → I420 → `NativeVideoSource` (faixa de tela do LiveKit).

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use livekit::webrtc::{
    desktop_capturer::{
        CaptureError, DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
    },
    native::yuv_helper,
    video_frame::{I420Buffer, VideoFrame, VideoRotation},
    video_source::native::NativeVideoSource,
};

use crate::screen::{target_size, ShareQuality};
use crate::VoiceEvent;

/// Onde a tela capturada fica na área de trabalho: (x, y, largura, altura).
pub type ScreenRect = Arc<Mutex<(i32, i32, i32, i32)>>;

pub struct Capture {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Capture {
    /// Inicia a captura numa thread própria. `on_end` roda uma vez se a captura morrer sozinha
    /// (janela fechada, erro permanente); não roda em `stop()`.
    pub fn start(
        source_id: u64,
        monitor: bool,
        quality: ShareQuality,
        // mostrar o ponteiro do mouse na transmissão
        cursor: bool,
        video: NativeVideoSource,
        // (chave da prévia, canal de eventos): a minha própria transmissão aparece para mim
        preview: Option<(String, std::sync::mpsc::Sender<VoiceEvent>)>,
        // quem precisa saber onde a tela fica (acesso remoto)
        rect: Option<ScreenRect>,
        on_end: impl FnOnce(String) + Send + 'static,
    ) -> Result<Capture, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let stop2 = stop.clone();
        let thread = thread::Builder::new()
            .name("novinho-capture".into())
            .spawn(move || {
                // O Windows dorme em passos de ~15,6 ms por padrão: a 30 fps isso dava ~20 quadros reais. Pede 1 ms.
                let _timer = TimerRes::new();
                let kind = if monitor {
                    DesktopCaptureSourceType::Screen
                } else {
                    DesktopCaptureSourceType::Window
                };
                let mut opts = DesktopCapturerOptions::new(kind);
                opts.set_include_cursor(cursor);
                let Some(mut cap) = DesktopCapturer::new(opts) else {
                    let _ = ready_tx.send(Err("não foi possível iniciar a captura de tela".into()));
                    return;
                };
                let Some(src) = cap.get_source_list().into_iter().find(|s| s.id() == source_id)
                else {
                    let _ = ready_tx.send(Err("a janela ou tela escolhida não existe mais".into()));
                    return;
                };
                let failed: Arc<Mutex<Option<CaptureError>>> = Arc::new(Mutex::new(None));
                let failed2 = failed.clone();
                cap.start_capture(Some(src), move |res| match res {
                    Ok(frame) => {
                        let (w, h) = (frame.width() as u32, frame.height() as u32);
                        if w < 2 || h < 2 {
                            return;
                        }
                        if let Some(rect) = &rect {
                            *rect.lock().unwrap() = (frame.left(), frame.top(), w as i32, h as i32);
                        }
                        let mut buf = I420Buffer::new(w, h);
                        // monitor: a captura não traz o ponteiro do mouse, então ele é desenhado aqui (se a pessoa quiser)
                        let mut with_cursor: Vec<u8> = Vec::new();
                        let pixels: &[u8] = if monitor && cursor {
                            with_cursor = frame.data().to_vec();
                            crate::cursor::draw(&mut with_cursor, w as usize, h as usize, frame.stride() as usize, frame.left(), frame.top());
                            &with_cursor
                        } else {
                            frame.data()
                        };
                        let (sy, su, sv) = buf.strides();
                        {
                            let (y, u, v) = buf.data_mut();
                            yuv_helper::argb_to_i420(
                                pixels,
                                frame.stride(),
                                y,
                                sy,
                                u,
                                su,
                                v,
                                sv,
                                w as i32,
                                h as i32,
                            );
                        }
                        let (tw, th) = target_size(quality, w, h);
                        if (tw, th) != (w, h) {
                            buf = buf.scale(tw as i32, th as i32);
                        }
                        // ver a minha própria transmissão: só quando pedido; no tamanho e na taxa escolhidos
                        if let Some((_, events)) = &preview {
                            if crate::viewer::self_view() {
                                crate::viewer::store_slot(&buf, events);
                            }
                        }
                        video.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buf));
                    }
                    Err(CaptureError::Temporary) => {}
                    Err(e) => *failed2.lock().unwrap() = Some(e),
                });
                let _ = ready_tx.send(Ok(()));

                let period = Duration::from_secs_f64(1.0 / quality.fps as f64);
                let mut next = Instant::now();
                while !stop2.load(Ordering::Relaxed) {
                    cap.capture_frame();
                    if failed.lock().unwrap().is_some() {
                        on_end("a janela transmitida foi fechada".into());
                        return;
                    }
                    next += period;
                    let now = Instant::now();
                    if next > now {
                        thread::sleep(next - now);
                    } else {
                        next = now; // atrasou: não acumula
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Capture { stop, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err("a captura de tela não respondeu".into())
            }
        }
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// Pede ao Windows temporizador de 1 ms enquanto existir (devolve ao destruir).
struct TimerRes;

impl TimerRes {
    fn new() -> Self {
        #[cfg(windows)]
        unsafe {
            windows::Win32::Media::timeBeginPeriod(1);
        }
        TimerRes
    }
}

impl Drop for TimerRes {
    fn drop(&mut self) {
        #[cfg(windows)]
        unsafe {
            windows::Win32::Media::timeEndPeriod(1);
        }
    }
}
