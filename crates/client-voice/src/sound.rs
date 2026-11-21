//! Sons curtinhos e suaves da call (entrar, sair, mutar, assistir). Gerados na hora, sem arquivos:
//! cada som é um "pum" de poucos milissegundos, tocado pelo Windows na saída padrão.

use std::sync::OnceLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sound {
    /// Eu ou alguém entrou na call.
    Join,
    Leave,
    /// Outra pessoa entrou / saiu da call em que estou (mais baixinho e com duas notas).
    PeerJoin,
    PeerLeave,
    MicMute,
    MicUnmute,
    DeafMute,
    DeafUnmute,
    /// Alguém começou/parou de assistir à minha transmissão.
    WatchStart,
    WatchStop,
}

const RATE: u32 = 44_100;

/// Um "pum": seno com deslize de frequência (`f0` → `f1`), ataque rápido e queda suave.
/// `warm` soma o 2º harmônico, o que dá um timbre mais "redondo" (usado no fone).
fn blip(f0: f32, f1: f32, ms: u32, volume: f32, warm: f32) -> Vec<i16> {
    let n = (RATE * ms / 1000) as usize;
    let mut out = Vec::with_capacity(n);
    let mut phase = 0.0f32;
    for i in 0..n {
        let t = i as f32 / n as f32;
        let f = f0 + (f1 - f0) * t;
        phase += 2.0 * std::f32::consts::PI * f / RATE as f32;
        let attack = (i as f32 / (RATE as f32 * 0.004)).min(1.0);
        let decay = (-5.0 * t).exp() * (1.0 - t).max(0.0);
        let s = (phase.sin() + warm * (2.0 * phase).sin()) / (1.0 + warm);
        out.push((s * attack * decay * volume * i16::MAX as f32) as i16);
    }
    out
}

/// Junta pedaços de som e embrulha num arquivo WAV (mono, 16 bits) em memória.
fn wav(parts: &[Vec<i16>]) -> Vec<u8> {
    let samples: Vec<i16> = parts.iter().flatten().copied().collect();
    let data_len = (samples.len() * 2) as u32;
    let mut w = Vec::with_capacity(44 + data_len as usize);
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&RATE.to_le_bytes());
    w.extend_from_slice(&(RATE * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

fn silence(ms: u32) -> Vec<i16> {
    vec![0; (RATE * ms / 1000) as usize]
}

fn build(s: Sound) -> Vec<u8> {
    match s {
        Sound::Join => wav(&[blip(520.0, 780.0, 120, 0.22, 0.0)]),
        Sound::Leave => wav(&[blip(700.0, 430.0, 120, 0.22, 0.0)]),
        // entrou: duas notinhas subindo; saiu: duas descendo (bem suaves)
        Sound::PeerJoin => wav(&[blip(600.0, 640.0, 70, 0.13, 0.3), silence(20), blip(800.0, 860.0, 90, 0.13, 0.3)]),
        Sound::PeerLeave => wav(&[blip(560.0, 520.0, 70, 0.13, 0.3), silence(20), blip(400.0, 340.0, 100, 0.13, 0.3)]),
        Sound::MicMute => wav(&[blip(420.0, 300.0, 90, 0.2, 0.0)]),
        Sound::MicUnmute => wav(&[blip(360.0, 540.0, 90, 0.2, 0.0)]),
        // fone: dois pumzinhos mais graves e "redondos", para não confundir com o microfone
        Sound::DeafMute => wav(&[blip(330.0, 260.0, 80, 0.24, 0.6), silence(25), blip(250.0, 190.0, 100, 0.24, 0.6)]),
        Sound::DeafUnmute => wav(&[blip(220.0, 290.0, 80, 0.24, 0.6), silence(25), blip(300.0, 400.0, 100, 0.24, 0.6)]),
        Sound::WatchStart => wav(&[blip(640.0, 700.0, 60, 0.16, 0.0)]),
        Sound::WatchStop => wav(&[blip(520.0, 460.0, 60, 0.16, 0.0)]),
    }
}

fn bank() -> &'static [Vec<u8>; 10] {
    static BANK: OnceLock<[Vec<u8>; 10]> = OnceLock::new();
    BANK.get_or_init(|| {
        use Sound::*;
        [Join, Leave, PeerJoin, PeerLeave, MicMute, MicUnmute, DeafMute, DeafUnmute, WatchStart, WatchStop].map(build)
    })
}

fn index(s: Sound) -> usize {
    use Sound::*;
    match s {
        Join => 0,
        Leave => 1,
        MicMute => 2,
        MicUnmute => 3,
        DeafMute => 4,
        DeafUnmute => 5,
        WatchStart => 6,
        WatchStop => 7,
        PeerJoin => 8,
        PeerLeave => 9,
    }
}

/// Toca o som sem travar (o Windows toca em segundo plano). Um som novo corta o anterior.
pub fn play(s: Sound) {
    #[cfg(windows)]
    {
        use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        let data = &bank()[index(s)];
        // Os bytes ficam num `static`, então valem enquanto o Windows toca (SND_ASYNC).
        unsafe {
            let _ = PlaySoundW(windows::core::PCWSTR(data.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        }
    }
    #[cfg(not(windows))]
    let _ = s;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_sound_is_a_valid_short_wav() {
        for s in [Sound::Join, Sound::Leave, Sound::PeerJoin, Sound::PeerLeave, Sound::MicMute, Sound::MicUnmute, Sound::DeafMute, Sound::DeafUnmute, Sound::WatchStart, Sound::WatchStop] {
            let w = &bank()[index(s)];
            assert_eq!(&w[0..4], b"RIFF");
            assert_eq!(&w[8..12], b"WAVE");
            let len = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
            assert_eq!(w.len(), 44 + len);
            // sons curtos (menos de meio segundo) e nunca estourando o volume
            assert!(len / 2 < (RATE / 2) as usize);
            let peak = w[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs()).max().unwrap();
            assert!(peak > 1000 && peak < 12_000, "pico {peak}");
        }
    }
}
