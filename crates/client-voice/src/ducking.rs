//! Marca o áudio do PRÓPRIO Novinho como "não abaixar" (`IAudioSessionControl2::SetDuckingPreference`):
//! assim ele não fica mais baixo quando outro programa abre uma chamada. Isto NÃO impede o Windows de
//! abaixar os OUTROS programas; para isso existe a opção em Configurações > Voz e vídeo, que muda a
//! preferência do Windows (ver `desktop.rs` no app).

/// Marca todas as sessões de áudio deste processo (reprodução e captura) como "sem ducking".
/// Roda numa thread curta, porque usa COM. Pode ser chamada várias vezes: as sessões só passam a
/// existir depois que o áudio começa a tocar/gravar.
pub fn opt_out_async() {
    #[cfg(windows)]
    {
        let _ = std::thread::Builder::new().name("novinho-ducking".into()).spawn(|| unsafe { opt_out() });
    }
}

#[cfg(windows)]
unsafe fn opt_out() {
    use windows::{
        core::Interface,
        Win32::{
            Media::Audio::{
                eCapture, eCommunications, eConsole, eRender, IAudioSessionControl2, IAudioSessionManager2, IMMDeviceEnumerator,
                MMDeviceEnumerator,
            },
            System::Com::{CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_ALL, COINIT_MULTITHREADED},
        },
    };
    let inited = CoInitializeEx(None, COINIT_MULTITHREADED).is_ok();
    let pid = std::process::id();
    if let Ok(en) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) {
        for flow in [eRender, eCapture] {
            for role in [eConsole, eCommunications] {
                let Ok(dev) = en.GetDefaultAudioEndpoint(flow, role) else { continue };
                let Ok(mgr) = dev.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else { continue };
                let Ok(list) = mgr.GetSessionEnumerator() else { continue };
                let n = list.GetCount().unwrap_or(0);
                for i in 0..n {
                    let Ok(ctl) = list.GetSession(i) else { continue };
                    let Ok(c2) = ctl.cast::<IAudioSessionControl2>() else { continue };
                    if c2.GetProcessId().ok() == Some(pid) {
                        let _ = c2.SetDuckingPreference(true);
                    }
                }
            }
        }
    }
    if inited {
        CoUninitialize();
    }
}
