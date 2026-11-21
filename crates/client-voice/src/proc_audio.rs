//! Áudio de um programa só (WASAPI "process loopback", Windows 10 2004+).
//! - janela: INCLUI só a árvore de processos daquela janela;
//! - tela inteira: EXCLUI a árvore do próprio Novinho (senão as vozes da call voltariam como eco).
//! Entrega blocos de 10 ms (48 kHz, estéreo, i16) pelo callback.
use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::JoinHandle,
    time::Duration,
};

use windows::{
    core::{implement, Interface, Ref},
    Win32::{
        Foundation::HWND,
        Media::Audio::{
            ActivateAudioInterfaceAsync, IActivateAudioInterfaceAsyncOperation,
            IActivateAudioInterfaceCompletionHandler, IActivateAudioInterfaceCompletionHandler_Impl,
            IAudioCaptureClient, IAudioClient, AUDCLNT_SHAREMODE_SHARED, AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM,
            AUDCLNT_STREAMFLAGS_LOOPBACK, AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
            AUDIOCLIENT_ACTIVATION_PARAMS, AUDIOCLIENT_ACTIVATION_PARAMS_0,
            AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK, AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS,
            PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE, PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE,
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK, WAVEFORMATEX,
        },
        System::{
            Com::{CoInitializeEx, CoUninitialize, IAgileObject, COINIT_MULTITHREADED},
            Threading::GetCurrentProcessId,
        },
        UI::WindowsAndMessaging::GetWindowThreadProcessId,
    },
};

pub const SAMPLE_RATE: u32 = 48_000;
pub const CHANNELS: u32 = 2;
/// Amostras (por canal) em 10 ms.
const CHUNK: usize = (SAMPLE_RATE / 100) as usize;

/// Dono do processo de uma janela (id de janela = HWND).
pub fn window_pid(hwnd: u64) -> Option<u32> {
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(HWND(hwnd as usize as *mut _), Some(&mut pid)) };
    (pid != 0).then_some(pid)
}

pub struct ProcAudio {
    stop: Arc<AtomicBool>,
    th: Option<JoinHandle<()>>,
}

impl ProcAudio {
    /// `include = true`: só o processo `pid` (e filhos). `false`: tudo menos o Novinho.
    pub fn start(pid: Option<u32>, include: bool, on_chunk: impl FnMut(&[i16]) + Send + 'static) -> Result<Self, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
        let s2 = stop.clone();
        let th = std::thread::Builder::new()
            .name("novinho-proc-audio".into())
            .spawn(move || {
                unsafe {
                    let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                }
                run(pid, include, s2, ready_tx, on_chunk);
                unsafe { CoUninitialize() };
            })
            .map_err(|e| format!("thread de áudio: {e}"))?;
        match ready_rx.recv_timeout(Duration::from_secs(5)) {
            Ok(Ok(())) => Ok(Self { stop, th: Some(th) }),
            Ok(Err(e)) => {
                let _ = th.join();
                Err(e)
            }
            Err(_) => {
                stop.store(true, Ordering::SeqCst);
                Err("áudio do programa: tempo esgotado".into())
            }
        }
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.th.take() {
            let _ = t.join();
        }
    }
}

impl Drop for ProcAudio {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

#[implement(IActivateAudioInterfaceCompletionHandler, IAgileObject)]
struct Handler {
    tx: Mutex<mpsc::Sender<Result<IAudioClient, String>>>,
}

impl windows::Win32::System::Com::IAgileObject_Impl for Handler_Impl {}

impl IActivateAudioInterfaceCompletionHandler_Impl for Handler_Impl {
    fn ActivateCompleted(&self, op: Ref<'_, IActivateAudioInterfaceAsyncOperation>) -> windows::core::Result<()> {
        let res = (|| -> Result<IAudioClient, String> {
            let op = op.ok().map_err(|e| e.to_string())?;
            let mut hr = windows::core::HRESULT(0);
            let mut unk: Option<windows::core::IUnknown> = None;
            unsafe { op.GetActivateResult(&mut hr, &mut unk) }.map_err(|e| e.to_string())?;
            hr.ok().map_err(|e| format!("ativar áudio do processo: {e}"))?;
            unk.ok_or("sem interface")?.cast::<IAudioClient>().map_err(|e| e.to_string())
        })();
        let _ = self.tx.lock().unwrap().send(res);
        Ok(())
    }
}

/// PROPVARIANT do tipo VT_BLOB (layout x64: vt, 3 reservados, tamanho, ponteiro).
#[repr(C)]
struct BlobVariant {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    size: u32,
    _pad: u32,
    data: *mut u8,
}

fn activate(pid: u32, include: bool) -> Result<IAudioClient, String> {
    let mut params = AUDIOCLIENT_ACTIVATION_PARAMS {
        ActivationType: AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK,
        Anonymous: AUDIOCLIENT_ACTIVATION_PARAMS_0 {
            ProcessLoopbackParams: AUDIOCLIENT_PROCESS_LOOPBACK_PARAMS {
                TargetProcessId: pid,
                ProcessLoopbackMode: if include {
                    PROCESS_LOOPBACK_MODE_INCLUDE_TARGET_PROCESS_TREE
                } else {
                    PROCESS_LOOPBACK_MODE_EXCLUDE_TARGET_PROCESS_TREE
                },
            },
        },
    };
    const VT_BLOB: u16 = 65;
    let pv = BlobVariant {
        vt: VT_BLOB,
        r1: 0,
        r2: 0,
        r3: 0,
        size: std::mem::size_of::<AUDIOCLIENT_ACTIVATION_PARAMS>() as u32,
        _pad: 0,
        data: &mut params as *mut _ as *mut u8,
    };
    let (tx, rx) = mpsc::channel();
    let handler: IActivateAudioInterfaceCompletionHandler = Handler { tx: Mutex::new(tx) }.into();
    let _op = unsafe {
        ActivateAudioInterfaceAsync(
            VIRTUAL_AUDIO_DEVICE_PROCESS_LOOPBACK,
            &IAudioClient::IID,
            Some(&pv as *const _ as *const _),
            &handler,
        )
    }
    .map_err(|e| format!("áudio do programa indisponível: {e}"))?;
    rx.recv_timeout(Duration::from_secs(4)).map_err(|_| "áudio do programa: sem resposta".to_string())?
}

fn run(
    pid: Option<u32>,
    include: bool,
    stop: Arc<AtomicBool>,
    ready: mpsc::Sender<Result<(), String>>,
    mut on_chunk: impl FnMut(&[i16]),
) {
    let setup = (|| -> Result<(IAudioClient, IAudioCaptureClient), String> {
        let target = match (pid, include) {
            (Some(p), _) => p,
            (None, true) => return Err("janela sem processo".into()),
            (None, false) => unsafe { GetCurrentProcessId() },
        };
        let client = activate(target, include)?;
        let fmt = WAVEFORMATEX {
            wFormatTag: 1, // PCM
            nChannels: CHANNELS as u16,
            nSamplesPerSec: SAMPLE_RATE,
            nAvgBytesPerSec: SAMPLE_RATE * CHANNELS * 2,
            nBlockAlign: (CHANNELS * 2) as u16,
            wBitsPerSample: 16,
            cbSize: 0,
        };
        unsafe {
            client
                .Initialize(
                    AUDCLNT_SHAREMODE_SHARED,
                    AUDCLNT_STREAMFLAGS_LOOPBACK | AUDCLNT_STREAMFLAGS_AUTOCONVERTPCM | AUDCLNT_STREAMFLAGS_SRC_DEFAULT_QUALITY,
                    1_000_000, // 100 ms
                    0,
                    &fmt,
                    None,
                )
                .map_err(|e| format!("iniciar áudio do programa: {e}"))?;
            let cap = client.GetService::<IAudioCaptureClient>().map_err(|e| e.to_string())?;
            client.Start().map_err(|e| e.to_string())?;
            Ok((client, cap))
        }
    })();
    let (client, cap) = match setup {
        Ok(v) => {
            let _ = ready.send(Ok(()));
            v
        }
        Err(e) => {
            let _ = ready.send(Err(e));
            return;
        }
    };

    let mut acc: Vec<i16> = Vec::with_capacity(CHUNK * CHANNELS as usize * 4);
    while !stop.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(8));
        loop {
            let n = match unsafe { cap.GetNextPacketSize() } {
                Ok(n) => n,
                Err(_) => {
                    stop.store(true, Ordering::SeqCst);
                    break;
                }
            };
            if n == 0 {
                break;
            }
            let mut data: *mut u8 = std::ptr::null_mut();
            let (mut frames, mut flags) = (0u32, 0u32);
            if unsafe { cap.GetBuffer(&mut data, &mut frames, &mut flags, None, None) }.is_err() {
                break;
            }
            let samples = frames as usize * CHANNELS as usize;
            if flags & 2 != 0 || data.is_null() {
                acc.extend(std::iter::repeat(0i16).take(samples));
            } else {
                acc.extend_from_slice(unsafe { std::slice::from_raw_parts(data as *const i16, samples) });
            }
            let _ = unsafe { cap.ReleaseBuffer(frames) };
            while acc.len() >= CHUNK * CHANNELS as usize {
                on_chunk(&acc[..CHUNK * CHANNELS as usize]);
                acc.drain(..CHUNK * CHANNELS as usize);
            }
        }
    }
    unsafe {
        let _ = client.Stop();
    }
}
