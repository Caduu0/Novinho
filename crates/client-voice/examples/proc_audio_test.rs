//! Teste manual: captura o áudio do sistema (menos este processo) por 5 s e imprime o pico.
//! Uso: proc_audio_test [pid_para_incluir]
use std::{
    sync::{
        atomic::{AtomicI32, AtomicU32, Ordering},
        Arc,
    },
    time::Duration,
};

use novinho_client_voice::proc_audio::ProcAudio;

fn main() {
    let pid = std::env::args().nth(1).and_then(|s| s.parse::<u32>().ok());
    let peak = Arc::new(AtomicI32::new(0));
    let chunks = Arc::new(AtomicU32::new(0));
    let (p2, c2) = (peak.clone(), chunks.clone());
    let pa = ProcAudio::start(pid, pid.is_some(), move |c| {
        c2.fetch_add(1, Ordering::Relaxed);
        let m = c.iter().map(|s| (*s as i32).abs()).max().unwrap_or(0);
        p2.fetch_max(m, Ordering::Relaxed);
    });
    match pa {
        Ok(pa) => {
            std::thread::sleep(Duration::from_secs(5));
            pa.stop();
            println!("blocos={} pico={}", chunks.load(Ordering::Relaxed), peak.load(Ordering::Relaxed));
        }
        Err(e) => println!("ERRO: {e}"),
    }
}
