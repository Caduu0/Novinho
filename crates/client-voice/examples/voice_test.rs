//! Teste manual: cargo run -p novinho-client-voice --example voice_test -- <url> <token> [segundos]
//! Entra na sala, imprime quem estÃ¡ e quem fala, e sai.

use std::{sync::mpsc, time::{Duration, Instant}};

use novinho_client_voice::{spawn, VoiceCmd, VoiceEvent};

struct L;
impl log::Log for L {
    fn enabled(&self, m: &log::Metadata) -> bool { m.level() <= log::Level::Info }
    fn log(&self, r: &log::Record) { if self.enabled(r.metadata()) { println!("[{}] {}", r.level(), r.args()); } }
    fn flush(&self) {}
}
static LOGGER: L = L;

fn main() {
    let _ = log::set_logger(&LOGGER); log::set_max_level(log::LevelFilter::Info);
    let mut a = std::env::args().skip(1);
    let url = a.next().expect("url");
    let token = a.next().expect("token");
    let secs: u64 = a.next().and_then(|s| s.parse().ok()).unwrap_or(15);

    let (tx, rx) = mpsc::channel();
    let v = spawn(tx);
    v.send(VoiceCmd::Join { url, token });
    let end = Instant::now() + Duration::from_secs(secs);
    while Instant::now() < end {
        match rx.recv_timeout(Duration::from_millis(500)) {
            Ok(VoiceEvent::Peers(p)) => println!("peers: {p:?}"),
            Ok(e) => println!("{e:?}"),
            Err(_) => {}
        }
    }
    v.send(VoiceCmd::Leave);
    std::thread::sleep(Duration::from_secs(1));
    println!("fim");
}

