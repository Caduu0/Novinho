//! Webcam (Media Foundation do Windows) → I420 → faixa de câmera do LiveKit.
//! O quadro também vai para a pré-visualização local (a própria câmera aparece no meu quadrado).

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::Sender,
        Arc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use livekit::webrtc::{
    native::yuv_helper,
    video_frame::{I420Buffer, VideoFrame, VideoRotation},
    video_source::native::NativeVideoSource,
};

use crate::VoiceEvent;

pub struct Camera {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(windows)]
mod mf {
    use windows::{
        core::PWSTR,
        Win32::{
            Media::MediaFoundation::*,
            System::Com::{CoInitializeEx, CoTaskMemFree, COINIT_MULTITHREADED},
        },
    };

    /// Liga COM e o Media Foundation nesta thread (pode ser chamado várias vezes).
    pub fn init() -> Result<(), String> {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            MFStartup(MF_VERSION, MFSTARTUP_FULL).map_err(|e| format!("Media Foundation: {e}"))
        }
    }

    /// Câmeras ligadas (nome amigável + ativador).
    pub fn devices() -> Result<Vec<(String, IMFActivate)>, String> {
        unsafe {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 1).map_err(|e| e.to_string())?;
            let attrs = attrs.ok_or("sem atributos")?;
            attrs
                .SetGUID(&MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID)
                .map_err(|e| e.to_string())?;
            let mut arr: *mut Option<IMFActivate> = std::ptr::null_mut();
            let mut n = 0u32;
            MFEnumDeviceSources(&attrs, &mut arr, &mut n).map_err(|e| e.to_string())?;
            let mut out = Vec::new();
            for i in 0..n as usize {
                if let Some(a) = (*arr.add(i)).take() {
                    let mut name = PWSTR::null();
                    let mut len = 0u32;
                    let nm = if a.GetAllocatedString(&MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME, &mut name, &mut len).is_ok() {
                        let s = name.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(name.0 as *const _));
                        s
                    } else {
                        String::new()
                    };
                    out.push((nm, a));
                }
            }
            if !arr.is_null() {
                CoTaskMemFree(Some(arr as *const _));
            }
            Ok(out)
        }
    }

    pub struct Reader {
        reader: IMFSourceReader,
        pub w: u32,
        pub h: u32,
        /// Quadro de baixo para cima (stride negativo)?
        flipped: bool,
        idx: u32,
    }

    impl Reader {
        pub fn open(act: &IMFActivate) -> Result<Reader, String> {
            unsafe {
                let source: IMFMediaSource = act.ActivateObject().map_err(|e| format!("abrir a câmera: {e}"))?;
                let mut ra: Option<IMFAttributes> = None;
                MFCreateAttributes(&mut ra, 1).map_err(|e| e.to_string())?;
                let ra = ra.ok_or("sem atributos")?;
                // deixa o Windows converter o formato da câmera (MJPG, YUY2…) para RGB32
                ra.SetUINT32(&MF_SOURCE_READER_ENABLE_VIDEO_PROCESSING, 1).map_err(|e| e.to_string())?;
                let reader = MFCreateSourceReaderFromMediaSource(&source, &ra).map_err(|e| format!("ler a câmera: {e}"))?;
                let idx = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
                let mt = MFCreateMediaType().map_err(|e| e.to_string())?;
                mt.SetGUID(&MF_MT_MAJOR_TYPE, &MFMediaType_Video).map_err(|e| e.to_string())?;
                mt.SetGUID(&MF_MT_SUBTYPE, &MFVideoFormat_RGB32).map_err(|e| e.to_string())?;
                reader.SetCurrentMediaType(idx, None, &mt).map_err(|e| format!("formato da câmera: {e}"))?;
                let cur = reader.GetCurrentMediaType(idx).map_err(|e| e.to_string())?;
                let size = cur.GetUINT64(&MF_MT_FRAME_SIZE).map_err(|e| e.to_string())?;
                let (w, h) = ((size >> 32) as u32, size as u32);
                let stride = cur.GetUINT32(&MF_MT_DEFAULT_STRIDE).map(|s| s as i32).unwrap_or(w as i32 * 4);
                Ok(Reader { reader, w, h, flipped: stride < 0, idx })
            }
        }

        /// Próximo quadro BGRA de cima para baixo (`None` = ainda sem quadro; `Err` = câmera sumiu).
        pub fn next(&mut self) -> Result<Option<Vec<u8>>, String> {
            unsafe {
                let mut flags = 0u32;
                let mut sample: Option<IMFSample> = None;
                self.reader
                    .ReadSample(self.idx, 0, None, Some(&mut flags), None, Some(&mut sample))
                    .map_err(|e| e.to_string())?;
                if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
                    return Err("a câmera foi desconectada".into());
                }
                let Some(sample) = sample else { return Ok(None) };
                let buf = sample.ConvertToContiguousBuffer().map_err(|e| e.to_string())?;
                let mut p: *mut u8 = std::ptr::null_mut();
                let mut len = 0u32;
                buf.Lock(&mut p, None, Some(&mut len)).map_err(|e| e.to_string())?;
                let need = (self.w * self.h * 4) as usize;
                let mut out = Vec::new();
                if !p.is_null() && len as usize >= need {
                    let src = std::slice::from_raw_parts(p, need);
                    if self.flipped {
                        let row = (self.w * 4) as usize;
                        out.reserve(need);
                        for y in (0..self.h as usize).rev() {
                            out.extend_from_slice(&src[y * row..(y + 1) * row]);
                        }
                    } else {
                        out.extend_from_slice(src);
                    }
                }
                let _ = buf.Unlock();
                Ok(if out.is_empty() { None } else { Some(out) })
            }
        }
    }
}

/// Nomes das câmeras ligadas ao PC.
pub fn list() -> Vec<String> {
    #[cfg(windows)]
    {
        if mf::init().is_err() {
            return Vec::new();
        }
        return mf::devices().map(|d| d.into_iter().map(|x| x.0).collect()).unwrap_or_default();
    }
    #[cfg(not(windows))]
    Vec::new()
}

impl Camera {
    /// Liga a câmera `device` ("" = a primeira). `on_end` roda se ela sumir sozinha.
    #[cfg(windows)]
    pub fn start(
        device: &str,
        video: NativeVideoSource,
        my_id: String,
        events: Sender<VoiceEvent>,
        on_end: impl FnOnce(String) + Send + 'static,
    ) -> Result<Camera, String> {
        let device = device.to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let stop2 = stop.clone();
        let thread = thread::Builder::new()
            .name("novinho-camera".into())
            .spawn(move || {
                let opened = (|| -> Result<mf::Reader, String> {
                    mf::init()?;
                    let list = mf::devices()?;
                    let act = list
                        .iter()
                        .find(|(n, _)| !device.is_empty() && *n == device)
                        .or(list.first())
                        .ok_or("nenhuma câmera encontrada")?;
                    mf::Reader::open(&act.1)
                })();
                let mut reader = match opened {
                    Ok(r) => {
                        let _ = ready_tx.send(Ok(()));
                        r
                    }
                    Err(e) => {
                        let _ = ready_tx.send(Err(e));
                        return;
                    }
                };
                let (w, h) = (reader.w, reader.h);
                let mut last_preview = Instant::now() - Duration::from_secs(1);
                let mut bad = 0u32;
                while !stop2.load(Ordering::Relaxed) {
                    match reader.next() {
                        Ok(Some(bgra)) => {
                            bad = 0;
                            let mut buf = I420Buffer::new(w, h);
                            let (sy, su, sv) = buf.strides();
                            {
                                let (y, u, v) = buf.data_mut();
                                yuv_helper::argb_to_i420(&bgra, w * 4, y, sy, u, su, v, sv, w as i32, h as i32);
                            }
                            if last_preview.elapsed() >= Duration::from_millis(66) {
                                last_preview = Instant::now();
                                crate::viewer::store_cam(&my_id, &mut buf, &events);
                            }
                            video.capture_frame(&VideoFrame::new(VideoRotation::VideoRotation0, buf));
                        }
                        Ok(None) => thread::sleep(Duration::from_millis(5)),
                        Err(e) => {
                            bad += 1;
                            if bad > 3 {
                                on_end(e);
                                return;
                            }
                            thread::sleep(Duration::from_millis(50));
                        }
                    }
                }
            })
            .map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(Duration::from_secs(8)) {
            Ok(Ok(())) => Ok(Camera { stop, thread: Some(thread) }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::Relaxed);
                Err("a câmera não respondeu".into())
            }
        }
    }

    #[cfg(not(windows))]
    pub fn start(
        _: &str,
        _: NativeVideoSource,
        _: String,
        _: Sender<VoiceEvent>,
        _: impl FnOnce(String) + Send + 'static,
    ) -> Result<Camera, String> {
        Err("câmera só no Windows".into())
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}
