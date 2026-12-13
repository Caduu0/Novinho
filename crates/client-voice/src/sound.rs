//! Sons do app (call, microfone, transmissão, mensagens). Gerados na hora, sem arquivos: cada função
//! tem a sua melodia (quem chega sobe, quem sai desce) e há três timbres para escolher. Tocados pelo
//! Windows na saída padrão.

use std::sync::{
    atomic::{AtomicU8, Ordering},
    OnceLock,
};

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
    /// Mensagem nova / alguém me mencionou (menos da conversa que está na tela).
    Message,
    Mention,
}

const RATE: u32 = 44_100;

/// Timbres à escolha, na ordem em que aparecem na tela.
pub const VARIANTS: [&str; 3] = ["Suave", "Marimba", "Gota"];

/// Uma nota no timbre `variant`. `glide` desliza a frequência (0.25 = sobe 25 % até o fim).
fn note(variant: usize, freq: f32, ms: u32, glide: f32) -> Vec<f32> {
    // (harmônico, força), ataque em ms, queda da fundamental e quanto os agudos caem a mais
    let (partials, attack_ms, decay, faster): ([(f32, f32); 3], f32, f32, f32) = match variant {
        0 => ([(1.0, 1.0), (2.0, 0.16), (3.0, 0.04)], 14.0, 7.0, 9.0),
        1 => ([(1.0, 1.0), (3.93, 0.30), (9.2, 0.05)], 3.0, 13.0, 28.0),
        _ => ([(1.0, 1.0), (2.0, 0.08), (3.0, 0.0)], 5.0, 15.0, 20.0),
    };
    let n = (RATE * ms / 1000) as usize;
    let mut out = Vec::with_capacity(n);
    let mut phases = [0.0f32; 3];
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let u = i as f32 / n as f32;
        let mut f = freq * (1.0 + glide * u);
        // a "gota" chega na nota escorregando (de baixo quando é animada, de cima quando é triste)
        if variant == 2 {
            let from = if glide < 0.0 { 1.45 } else { 0.68 };
            f *= 1.0 + (from - 1.0) * (-t * 90.0).exp();
        }
        let attack = (t * 1000.0 / attack_ms).min(1.0);
        // some de vez no fim, sem estalo
        let tail = ((1.0 - u) * 6.0).min(1.0);
        let mut s = 0.0;
        for (k, (mult, amp)) in partials.iter().enumerate() {
            phases[k] += 2.0 * std::f32::consts::PI * f * mult / RATE as f32;
            s += phases[k].sin() * amp * (-t * (decay + faster * k as f32)).exp();
        }
        out.push(s * attack * tail);
    }
    out
}

/// Soma `src` em `dst` a partir de `at_ms` (estica `dst` se precisar).
fn put(dst: &mut Vec<f32>, src: &[f32], at_ms: u32) {
    let start = (RATE * at_ms / 1000) as usize;
    if dst.len() < start + src.len() {
        dst.resize(start + src.len(), 0.0);
    }
    for (i, s) in src.iter().enumerate() {
        dst[start + i] += s;
    }
}

/// Eco curtinho (uma repetição mais baixa), dá corpo sem virar reverb.
fn echo(buf: &mut Vec<f32>, delay_ms: u32, gain: f32) {
    let copy = buf.clone();
    let start = (RATE * delay_ms / 1000) as usize;
    buf.resize(copy.len() + start, 0.0);
    for (i, s) in copy.iter().enumerate() {
        buf[start + i] += s * gain;
    }
}

/// Ajusta o volume pelo pico (`peak` de 0 a 1 do máximo) e converte para 16 bits.
fn finish(mut buf: Vec<f32>, peak: f32) -> Vec<i16> {
    let max = buf.iter().fold(0.0f32, |m, v| m.max(v.abs())).max(1e-6);
    let k = peak * i16::MAX as f32 / max;
    // últimos milissegundos descem a zero (nunca termina com estalo)
    let fade = (RATE as usize / 200).min(buf.len());
    let len = buf.len();
    for i in 0..fade {
        buf[len - 1 - i] *= i as f32 / fade as f32;
    }
    buf.iter().map(|v| (v * k) as i16).collect()
}

/// Junta pedaços de som e embrulha num arquivo WAV (mono, 16 bits) em memória.
fn wav(samples: Vec<i16>) -> Vec<u8> {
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

/// A melodia de cada função: (semitons a partir do dó 5, início em ms, duração em ms, deslize).
fn motif(s: Sound) -> &'static [(i32, u32, u32, f32)] {
    match s {
        // entrei: acorde maior subindo / saí: menor descendo, mais devagar
        Sound::Join => &[(-5, 0, 140, 0.0), (0, 90, 140, 0.0), (4, 180, 250, 0.0)],
        Sound::Leave => &[(3, 0, 150, 0.0), (0, 120, 150, 0.0), (-5, 240, 280, 0.0)],
        // outra pessoa: só duas notas
        Sound::PeerJoin => &[(-3, 0, 100, 0.0), (2, 90, 200, 0.0)],
        Sound::PeerLeave => &[(0, 0, 110, 0.0), (-3, 100, 230, 0.0)],
        // microfone: um toque só, escorregando para baixo ou para cima
        Sound::MicMute => &[(-7, 0, 130, -0.25)],
        Sound::MicUnmute => &[(0, 0, 130, 0.25)],
        // fone: dois toques graves
        Sound::DeafMute => &[(-9, 0, 90, -0.05), (-12, 110, 160, -0.05)],
        Sound::DeafUnmute => &[(-5, 0, 90, 0.05), (2, 110, 160, 0.05)],
        // começaram a assistir: brilho subindo / pararam: um assobio só, caindo
        Sound::WatchStart => &[(7, 0, 80, 0.0), (11, 55, 80, 0.0), (14, 110, 80, 0.0), (19, 165, 200, 0.0)],
        Sound::WatchStop => &[(12, 0, 320, -0.45)],
        // mensagem: dois pingos agudos / menção: dois repetidos e um mais alto
        Sound::Message => &[(7, 0, 90, 0.0), (12, 75, 200, 0.0)],
        Sound::Mention => &[(9, 0, 90, 0.0), (9, 110, 90, 0.0), (16, 220, 260, 0.0)],
    }
}

fn build(s: Sound, variant: usize) -> Vec<u8> {
    let mut buf = Vec::new();
    for (semi, at, ms, glide) in motif(s) {
        let freq = 523.25 * 2f32.powf(*semi as f32 / 12.0);
        put(&mut buf, &note(variant, freq, *ms, *glide), *at);
    }
    if variant == 0 {
        echo(&mut buf, 55, 0.12);
    }
    let peak = match s {
        Sound::PeerJoin | Sound::PeerLeave => 0.17,
        Sound::WatchStart | Sound::WatchStop => 0.19,
        Sound::Mention => 0.31,
        _ => 0.25,
    };
    wav(finish(buf, peak))
}

const ALL: [Sound; 12] = [
    Sound::Join, Sound::Leave, Sound::PeerJoin, Sound::PeerLeave, Sound::MicMute, Sound::MicUnmute,
    Sound::DeafMute, Sound::DeafUnmute, Sound::WatchStart, Sound::WatchStop, Sound::Message, Sound::Mention,
];

fn bank() -> &'static [[Vec<u8>; 3]; 12] {
    static BANK: OnceLock<[[Vec<u8>; 3]; 12]> = OnceLock::new();
    BANK.get_or_init(|| ALL.map(|s| [build(s, 0), build(s, 1), build(s, 2)]))
}

/// Timbre escolhido para cada função.
static CHOICE: [AtomicU8; 12] = [const { AtomicU8::new(0) }; 12];

pub fn set_variant(s: Sound, variant: u8) {
    CHOICE[index(s)].store(variant.min(2), Ordering::Relaxed);
}

pub fn variant(s: Sound) -> u8 {
    CHOICE[index(s)].load(Ordering::Relaxed)
}

fn index(s: Sound) -> usize {
    use Sound::*;
    match s {
        Join => 0,
        Leave => 1,
        PeerJoin => 2,
        PeerLeave => 3,
        MicMute => 4,
        MicUnmute => 5,
        DeafMute => 6,
        DeafUnmute => 7,
        WatchStart => 8,
        WatchStop => 9,
        Message => 10,
        Mention => 11,
    }
}

/// Toca o som sem travar (o Windows toca em segundo plano). Um som novo corta o anterior.
pub fn play(s: Sound) {
    #[cfg(windows)]
    {
        use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_MEMORY, SND_NODEFAULT};
        let data = &bank()[index(s)][variant(s) as usize];
        // Os bytes ficam num `static`, então valem enquanto o Windows toca (SND_ASYNC).
        unsafe {
            let _ = PlaySoundW(windows::core::PCWSTR(data.as_ptr() as *const u16), None, SND_MEMORY | SND_ASYNC | SND_NODEFAULT);
        }
    }
    #[cfg(not(windows))]
    let _ = s;
}

/// Toca um .wav escolhido pela pessoa.
pub fn play_file(path: &std::path::Path) {
    #[cfg(windows)]
    {
        use windows::Win32::Media::Audio::{PlaySoundW, SND_ASYNC, SND_FILENAME, SND_NODEFAULT};
        let wide: Vec<u16> = path.as_os_str().to_string_lossy().encode_utf16().chain([0]).collect();
        // o nome do arquivo é copiado pelo Windows antes de a função voltar
        unsafe {
            let _ = PlaySoundW(windows::core::PCWSTR(wide.as_ptr()), None, SND_FILENAME | SND_ASYNC | SND_NODEFAULT);
        }
    }
    #[cfg(not(windows))]
    let _ = path;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bank_order_matches_index() {
        for s in ALL {
            for v in 0..3 {
                assert_eq!(bank()[index(s)][v], build(s, v), "{s:?} toca o som errado");
            }
        }
    }

    #[test]
    fn every_sound_is_a_valid_short_wav() {
        for w in bank().iter().flatten() {
            assert_eq!(&w[0..4], b"RIFF");
            assert_eq!(&w[8..12], b"WAVE");
            let len = u32::from_le_bytes([w[40], w[41], w[42], w[43]]) as usize;
            assert_eq!(w.len(), 44 + len);
            // sons curtos e nunca estourando o volume
            assert!(len / 2 < (RATE * 3 / 5) as usize, "longo: {}", len / 2);
            let peak = w[44..].chunks(2).map(|c| i16::from_le_bytes([c[0], c[1]]).unsigned_abs()).max().unwrap();
            assert!(peak > 1000 && peak < 12_000, "pico {peak}");
        }
    }

    #[test]
    fn nenhum_som_repete() {
        let all: std::collections::HashSet<&Vec<u8>> = bank().iter().flatten().collect();
        assert_eq!(all.len(), 36);
    }

    #[test]
    fn quem_chega_sobe_e_quem_sai_desce() {
        // altura onde a melodia começa e onde termina (contando o deslize)
        let ends = |s| {
            let m = motif(s);
            let (a, b) = (m[0], m[m.len() - 1]);
            (a.0 as f32, b.0 as f32 + b.3 * 12.0)
        };
        use Sound::*;
        for s in [Join, PeerJoin, MicUnmute, DeafUnmute, WatchStart, Message, Mention] {
            assert!(ends(s).1 > ends(s).0, "{s:?} devia subir");
        }
        for s in [Leave, PeerLeave, MicMute, DeafMute, WatchStop] {
            assert!(ends(s).1 < ends(s).0, "{s:?} devia descer");
        }
    }
}
