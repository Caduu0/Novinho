//! Teste ponta a ponta de compartilhamento de tela (dois processos).
//! cargo run -p novinho-client-voice --example share_test -- <url> <token> share <720|1080> <fps> [segundos]
//! cargo run -p novinho-client-voice --example share_test -- <url> <token> watch [segundos]

use std::{
    sync::mpsc,
    time::{Duration, Instant},
};

use novinho_client_voice::{
    screen::{list_sources, Res, ShareQuality},
    spawn, take_frame, VoiceCmd, VoiceEvent,
};

fn main() {
    let mut a = std::env::args().skip(1);
    let url = a.next().expect("url");
    let token = a.next().expect("token");
    let role = a.next().expect("share|watch");
    let (tx, rx) = mpsc::channel();
    let v = spawn(tx);
    v.send(VoiceCmd::Join { url, token });

    if role == "share" {
        let res = if a.next().as_deref() == Some("1080") { Res::P1080 } else { Res::P720 };
        let fps: u32 = a.next().and_then(|s| s.parse().ok()).unwrap_or(30);
        let secs: u64 = a.next().and_then(|s| s.parse().ok()).unwrap_or(20);
        let (_wins, screens) = list_sources();
        let src = screens.first().expect("nenhuma tela");
        println!("SHARE fonte={} {}", src.id, src.title);
        let end = Instant::now() + Duration::from_secs(secs);
        let mut started = false;
        while Instant::now() < end {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(VoiceEvent::Joined) if !started => {
                    started = true;
                    v.send(VoiceCmd::StartShare { cursor: true, sound: true,
                        source_id: src.id,
                        monitor: true,
                        quality: ShareQuality { res, fps },
                    });
                }
                Ok(VoiceEvent::ShareStarted) => println!("SHARE comecou"),
                Ok(VoiceEvent::ShareStopped(w)) => println!("SHARE parou {w:?}"),
                Ok(VoiceEvent::Error(e)) => println!("ERRO {e}"),
                _ => {}
            }
        }
        v.send(VoiceCmd::StopShare);
        std::thread::sleep(Duration::from_secs(1));
        v.send(VoiceCmd::Leave);
        std::thread::sleep(Duration::from_secs(1));
    } else {
        let secs: u64 = a.next().and_then(|s| s.parse().ok()).unwrap_or(20);
        let end = Instant::now() + Duration::from_secs(secs);
        let (mut watching, mut frames, mut size) = (false, 0u32, (0, 0));
        let mut t0 = None;
        while Instant::now() < end {
            match rx.recv_timeout(Duration::from_millis(200)) {
                Ok(VoiceEvent::Peers(p)) if !watching => {
                    if let Some(s) = p.iter().find(|p| p.sharing && !p.local) {
                        println!("WATCH assistindo {}", s.name);
                        v.send(VoiceCmd::Watch(s.id.clone()));
                        watching = true;
                    }
                }
                Ok(VoiceEvent::FrameReady) => {
                    if let Some(f) = take_frame() {
                        t0.get_or_insert_with(Instant::now);
                        frames += 1;
                        if f.width * f.height > size.0 * size.1 { size = (f.width, f.height); }
                    }
                }
                Ok(VoiceEvent::Watching { ok, .. }) => println!("WATCH ok={ok}"),
                Ok(VoiceEvent::Error(e)) => println!("ERRO {e}"),
                _ => {}
            }
        }
        let el = t0.map(|t| t.elapsed().as_secs_f64()).unwrap_or(1.0);
        println!("QUADROS: {frames}  TAMANHO: {}x{}  FPS: {:.1}", size.0, size.1, frames as f64 / el);
        v.send(VoiceCmd::Unwatch);
        v.send(VoiceCmd::Leave);
        std::thread::sleep(Duration::from_secs(1));
        if frames < 10 {
            std::process::exit(1);
        }
    }
}
