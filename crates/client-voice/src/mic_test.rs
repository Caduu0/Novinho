//! Teste de microfone: captura o microfone e toca de volta na saída, só para a própria pessoa
//! (nada disso vai para a call). Usa o winmm (waveIn/waveOut), simples e sem depender do WebRTC.

use std::sync::{
    atomic::{AtomicBool, AtomicU32, Ordering},
    Arc,
};
use std::thread::{self, JoinHandle};
use std::time::Duration;

#[cfg(windows)]
use windows::Win32::Media::Audio::{
    waveInAddBuffer, waveInClose, waveInGetDevCapsW, waveInGetNumDevs, waveInOpen, waveInPrepareHeader, waveInReset, waveInStart,
    waveInUnprepareHeader, waveOutClose, waveOutGetDevCapsW, waveOutGetNumDevs, waveOutOpen, waveOutPrepareHeader, waveOutReset,
    waveOutUnprepareHeader, waveOutWrite, HWAVEIN, HWAVEOUT, WAVEFORMATEX, WAVEHDR, WAVEINCAPSW, WAVEOUTCAPSW, WAVE_FORMAT_PCM,
    WAVE_MAPPER,
};

pub struct MicTest {
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
}

impl MicTest {
    /// Começa a escutar. `mic` e `speaker` são nomes ("" = padrão do Windows).
    pub fn start(mic: &str, speaker: &str) -> Result<MicTest, String> {
        let stop = Arc::new(AtomicBool::new(false));
        let level = Arc::new(AtomicU32::new(0));
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<(), String>>();
        let (s2, l2) = (stop.clone(), level.clone());
        let (mic, speaker) = (mic.to_string(), speaker.to_string());
        let thread = thread::Builder::new()
            .name("novinho-mic-test".into())
            .spawn(move || run(&mic, &speaker, s2, l2, ready_tx))
            .map_err(|e| e.to_string())?;
        match ready_rx.recv_timeout(Duration::from_secs(3)) {
            Ok(Ok(())) => Ok(MicTest { stop, level, thread: Some(thread) }),
            Ok(Err(e)) => Err(e),
            Err(_) => Err("o microfone não respondeu".into()),
        }
    }

    /// Volume atual do microfone, de 0 a 100.
    pub fn level(&self) -> u32 {
        self.level.load(Ordering::Relaxed)
    }

    pub fn stop(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for MicTest {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

#[cfg(not(windows))]
fn run(_: &str, _: &str, _: Arc<AtomicBool>, _: Arc<AtomicU32>, ready: std::sync::mpsc::Sender<Result<(), String>>) {
    let _ = ready.send(Err("só no Windows".into()));
}

#[cfg(windows)]
const RATE: u32 = 48_000;
#[cfg(windows)]
const CHUNK: usize = 960 * 2; // 20 ms, 16 bits mono
#[cfg(windows)]
const N: usize = 8;

/// O winmm só guarda os 31 primeiros caracteres do nome do aparelho.
#[cfg(windows)]
fn wide_name(w: &[u16]) -> String {
    String::from_utf16_lossy(&w[..w.iter().position(|&c| c == 0).unwrap_or(w.len())])
}

#[cfg(windows)]
fn find_in(name: &str) -> u32 {
    if name.is_empty() {
        return WAVE_MAPPER;
    }
    unsafe {
        for i in 0..waveInGetNumDevs() {
            let mut caps = WAVEINCAPSW::default();
            if waveInGetDevCapsW(i as usize, &mut caps, std::mem::size_of::<WAVEINCAPSW>() as u32) == 0 {
                let pname = caps.szPname;
                let n = wide_name(&pname);
                if !n.is_empty() && name.starts_with(&n) {
                    return i;
                }
            }
        }
    }
    WAVE_MAPPER
}

#[cfg(windows)]
fn find_out(name: &str) -> u32 {
    if name.is_empty() {
        return WAVE_MAPPER;
    }
    unsafe {
        for i in 0..waveOutGetNumDevs() {
            let mut caps = WAVEOUTCAPSW::default();
            if waveOutGetDevCapsW(i as usize, &mut caps, std::mem::size_of::<WAVEOUTCAPSW>() as u32) == 0 {
                let pname = caps.szPname;
                let n = wide_name(&pname);
                if !n.is_empty() && name.starts_with(&n) {
                    return i;
                }
            }
        }
    }
    WAVE_MAPPER
}

#[cfg(windows)]
fn run(mic: &str, speaker: &str, stop: Arc<AtomicBool>, level: Arc<AtomicU32>, ready: std::sync::mpsc::Sender<Result<(), String>>) {
    const WHDR_DONE: u32 = 0x1;
    let fmt = WAVEFORMATEX {
        wFormatTag: WAVE_FORMAT_PCM as u16,
        nChannels: 1,
        nSamplesPerSec: RATE,
        nAvgBytesPerSec: RATE * 2,
        nBlockAlign: 2,
        wBitsPerSample: 16,
        cbSize: 0,
    };
    unsafe {
        let mut hin = HWAVEIN::default();
        if waveInOpen(Some(&mut hin), find_in(mic), &fmt, None, None, Default::default()) != 0 {
            let _ = ready.send(Err("não consegui abrir o microfone".into()));
            return;
        }
        let mut hout = HWAVEOUT::default();
        if waveOutOpen(Some(&mut hout), find_out(speaker), &fmt, None, None, Default::default()) != 0 {
            waveInClose(hin);
            let _ = ready.send(Err("não consegui abrir a saída de áudio".into()));
            return;
        }
        let hsz = std::mem::size_of::<WAVEHDR>() as u32;
        let mut in_buf: Vec<Vec<u8>> = (0..N).map(|_| vec![0u8; CHUNK]).collect();
        let mut out_buf: Vec<Vec<u8>> = (0..N).map(|_| vec![0u8; CHUNK]).collect();
        let mut in_hdr: Vec<WAVEHDR> = (0..N).map(|_| WAVEHDR::default()).collect();
        let mut out_hdr: Vec<WAVEHDR> = (0..N).map(|_| WAVEHDR::default()).collect();
        let mut out_used = [false; N];
        for i in 0..N {
            in_hdr[i].lpData = windows::core::PSTR(in_buf[i].as_mut_ptr());
            in_hdr[i].dwBufferLength = CHUNK as u32;
            waveInPrepareHeader(hin, &mut in_hdr[i], hsz);
            waveInAddBuffer(hin, &mut in_hdr[i], hsz);
            out_hdr[i].lpData = windows::core::PSTR(out_buf[i].as_mut_ptr());
            out_hdr[i].dwBufferLength = CHUNK as u32;
            waveOutPrepareHeader(hout, &mut out_hdr[i], hsz);
        }
        if waveInStart(hin) != 0 {
            let _ = ready.send(Err("não consegui iniciar a captura".into()));
        } else {
            let _ = ready.send(Ok(()));
            let mut cur = 0usize;
            let mut next_out = 0usize;
            while !stop.load(Ordering::Relaxed) {
                if in_hdr[cur].dwFlags & WHDR_DONE != 0 {
                    let got = (in_hdr[cur].dwBytesRecorded as usize).min(CHUNK);
                    // volume (pico) de 0 a 100, com um ganho para o medidor "mexer" em voz normal
                    // aplica o volume do microfone (0 a 200 %) para eu ouvir como os outros vão ouvir
                    let g = crate::mic_gain();
                    if (g - 1.0).abs() > 0.001 {
                        for c in in_buf[cur][..got].chunks_exact_mut(2) {
                            let v = (i16::from_le_bytes([c[0], c[1]]) as f32 * g).clamp(-32768.0, 32767.0) as i16;
                            c.copy_from_slice(&v.to_le_bytes());
                        }
                    }
                    let peak = in_buf[cur][..got].chunks_exact(2).map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs() as u32).max().unwrap_or(0);
                    level.store((peak * 100 / 12_000).min(100), Ordering::Relaxed);
                    // toca de volta (se o buffer de saída já terminou)
                    let o = next_out;
                    if !out_used[o] || out_hdr[o].dwFlags & WHDR_DONE != 0 {
                        out_buf[o][..got].copy_from_slice(&in_buf[cur][..got]);
                        out_hdr[o].dwBufferLength = got as u32;
                        out_hdr[o].dwFlags &= !WHDR_DONE;
                        waveOutWrite(hout, &mut out_hdr[o], hsz);
                        out_used[o] = true;
                        next_out = (o + 1) % N;
                    }
                    in_hdr[cur].dwFlags &= !WHDR_DONE;
                    waveInAddBuffer(hin, &mut in_hdr[cur], hsz);
                    cur = (cur + 1) % N;
                } else {
                    thread::sleep(Duration::from_millis(4));
                }
            }
        }
        level.store(0, Ordering::Relaxed);
        waveInReset(hin);
        waveOutReset(hout);
        for i in 0..N {
            waveInUnprepareHeader(hin, &mut in_hdr[i], hsz);
            waveOutUnprepareHeader(hout, &mut out_hdr[i], hsz);
        }
        waveInClose(hin);
        waveOutClose(hout);
    }
}
