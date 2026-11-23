//! Mede quantos quadros a captura de janela/tela entrega por segundo (sem rede).
//! cargo run --release -p novinho-client-voice --example capture_probe -- <trecho-do-título|screen> [fps-pedido]
use std::{
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc,
    },
    time::{Duration, Instant},
};

use livekit::webrtc::desktop_capturer::{DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions};

fn main() {
    let mut a = std::env::args().skip(1);
    let want = a.next().unwrap_or_else(|| "screen".into());
    let fps: f64 = a.next().and_then(|s| s.parse().ok()).unwrap_or(30.0);
    let monitor = want == "screen";
    let kind = if monitor { DesktopCaptureSourceType::Screen } else { DesktopCaptureSourceType::Window };
    let mut opts = DesktopCapturerOptions::new(kind);
    opts.set_include_cursor(true);
    let mut cap = DesktopCapturer::new(opts).expect("capturer");
    let list = cap.get_source_list();
    for s in &list {
        println!("fonte {} {}", s.id(), s.title());
    }
    let src = list
        .into_iter()
        .find(|s| monitor || s.title().to_lowercase().contains(&want.to_lowercase()))
        .expect("fonte não encontrada");
    println!("USANDO {} {}", src.id(), src.title());
    let ok = Arc::new(AtomicU32::new(0));
    let temp = Arc::new(AtomicU32::new(0));
    let size = Arc::new(std::sync::Mutex::new((0, 0)));
    let (ok2, temp2, size2) = (ok.clone(), temp.clone(), size.clone());
    let dump = std::env::var("DUMP").ok();
    cap.start_capture(Some(src), move |res| match res {
        Ok(f) => {
            let n = ok2.fetch_add(1, Ordering::Relaxed);
            if n == 20 {
                if let Some(p) = &dump {
                    let mut v = f.data().to_vec();
                    novinho_client_voice::cursor::draw(&mut v, f.width() as usize, f.height() as usize, f.stride() as usize, f.left(), f.top());
                    write_bmp(p, f.width() as u32, f.height() as u32, f.stride() as usize, &v);
                }
            }
            *size2.lock().unwrap() = (f.width(), f.height());
        }
        Err(_) => {
            temp2.fetch_add(1, Ordering::Relaxed);
        }
    });
    let period = Duration::from_secs_f64(1.0 / fps);
    let start = Instant::now();
    let mut next = start;
    let mut calls = 0u32;
    let mut worst = Duration::ZERO;
    while start.elapsed() < Duration::from_secs(10) {
        let t = Instant::now();
        cap.capture_frame();
        worst = worst.max(t.elapsed());
        calls += 1;
        next += period;
        let now = Instant::now();
        if next > now {
            std::thread::sleep(next - now);
        } else {
            next = now;
        }
    }
    let el = start.elapsed().as_secs_f64();
    println!(
        "chamadas {calls} ({:.1}/s)  quadros {} ({:.1}/s)  sem-quadro/erro {}  tamanho {:?}  pior chamada {:?}",
        calls as f64 / el,
        ok.load(Ordering::Relaxed),
        ok.load(Ordering::Relaxed) as f64 / el,
        temp.load(Ordering::Relaxed),
        size.lock().unwrap(),
        worst
    );
}

/// Grava o quadro (BGRA) como BMP de 32 bits, de cima para baixo.
fn write_bmp(path: &str, w: u32, h: u32, stride: usize, data: &[u8]) {
    let mut out = Vec::new();
    let size = 54 + (w * h * 4) as usize;
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&(size as u32).to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 0]);
    out.extend_from_slice(&54u32.to_le_bytes());
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&(-(h as i32)).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&[0; 24]);
    for y in 0..h as usize {
        out.extend_from_slice(&data[y * stride..y * stride + (w * 4) as usize]);
    }
    std::fs::write(path, out).unwrap();
}
