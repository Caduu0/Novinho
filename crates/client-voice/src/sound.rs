//! Sons da call (entrar, sair, mutar, assistir). Gerados na hora, sem arquivos: cada som é feito de
//! notas de "sino" macio (vários harmônicos que caem em ritmos diferentes), com um eco curtinho,
//! e tocado pelo Windows na saída padrão. Nada de apitos secos.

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
    /// Mensagem nova / alguém me mencionou (só com o app fora de foco).
    Message,
    Mention,
}

const RATE: u32 = 44_100;

/// Uma nota de sino: fundamental + harmônicos, ataque de 5 ms e queda exponencial (os agudos caem
/// mais rápido). `glide` desliza a frequência (0.3 = sobe 30 % até o fim). `bright` = brilho (0 a 1).
fn note(freq: f32, ms: u32, glide: f32, bright: f32) -> Vec<f32> {
    let n = (RATE * ms / 1000) as usize;
    let mut out = Vec::with_capacity(n);
    let partials = [(1.0f32, 1.0f32), (2.0, 0.42), (3.0, 0.2), (4.2, 0.09)];
    let mut phases = [0.0f32; 4];
    for i in 0..n {
        let t = i as f32 / RATE as f32;
        let u = i as f32 / n as f32;
        let f = freq * (1.0 + glide * u);
        let attack = (i as f32 / (RATE as f32 * 0.005)).min(1.0);
        // some de vez no fim, sem estalo
        let tail = ((1.0 - u) * 8.0).min(1.0);
        let mut s = 0.0;
        for (k, (mult, amp)) in partials.iter().enumerate() {
            phases[k] += 2.0 * std::f32::consts::PI * f * mult / RATE as f32;
            let decay = (-t * (7.0 + 9.0 * k as f32)).exp();
            let a = if k == 0 { *amp } else { amp * bright };
            s += phases[k].sin() * a * decay;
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

/// Monta um som: lista de (nota, início em ms), eco e volume final.
fn make(notes: &[(Vec<f32>, u32)], echo_ms: u32, echo_gain: f32, peak: f32) -> Vec<u8> {
    let mut buf = Vec::new();
    for (n, at) in notes {
        put(&mut buf, n, *at);
    }
    if echo_ms > 0 {
        echo(&mut buf, echo_ms, echo_gain);
    }
    wav(finish(buf, peak))
}

fn build(s: Sound) -> Vec<u8> {
    match s {
        // eu entrei: "plim" — duas notas claras subindo (quinta), a segunda brilha mais
        Sound::Join => make(&[(note(392.0, 110, 0.0, 0.45), 0), (note(523.0, 220, 0.0, 0.45), 85)], 60, 0.16, 0.30),
        // eu saí: "pum" — duas notas surdas descendo, sem eco
        Sound::Leave => make(&[(note(440.0, 100, 0.0, 0.25), 0), (note(294.0, 190, 0.0, 0.25), 85)], 0, 0.0, 0.28),
        // outra pessoa entrou / saiu: o mesmo gesto, bem mais baixinho
        Sound::PeerJoin => make(&[(note(523.0, 80, 0.0, 0.4), 0), (note(659.0, 150, 0.0, 0.4), 70)], 50, 0.14, 0.16),
        Sound::PeerLeave => make(&[(note(440.0, 80, 0.0, 0.25), 0), (note(330.0, 140, 0.0, 0.25), 70)], 0, 0.0, 0.15),
        // microfone: mutar = dois toques curtos descendo e abafados; desmutar = dois subindo e brilhantes
        Sound::MicMute => make(&[(note(587.0, 60, 0.0, 0.25), 0), (note(392.0, 110, 0.0, 0.25), 50)], 0, 0.0, 0.26),
        Sound::MicUnmute => make(&[(note(440.0, 60, 0.0, 0.6), 0), (note(659.0, 120, 0.0, 0.6), 50)], 40, 0.12, 0.26),
        // fone: mesmo gesto, uma oitava mais grave e mais cheio
        Sound::DeafMute => make(&[(note(392.0, 70, 0.0, 0.2), 0), (note(262.0, 130, 0.0, 0.2), 60)], 0, 0.0, 0.30),
        Sound::DeafUnmute => make(&[(note(330.0, 70, 0.0, 0.9), 0), (note(494.0, 140, 0.0, 0.9), 60)], 50, 0.14, 0.30),
        // alguém começou a assistir: dois "dings" subindo; parou: descendo
        Sound::WatchStart => make(&[(note(440.0, 130, 0.0, 0.5), 0), (note(587.0, 200, 0.0, 0.5), 75)], 60, 0.14, 0.22),
        Sound::WatchStop => make(&[(note(659.0, 140, 0.0, 0.3), 0), (note(440.0, 180, 0.0, 0.3), 70)], 0, 0.0, 0.22),
        // mensagem: um "ploc" curto; menção: três notas subindo, mais forte
        Sound::Message => make(&[(note(659.0, 90, 0.0, 0.35), 0), (note(880.0, 160, 0.0, 0.35), 60)], 45, 0.14, 0.26),
        Sound::Mention => make(&[(note(659.0, 90, 0.0, 0.6), 0), (note(880.0, 90, 0.0, 0.6), 90), (note(1175.0, 260, 0.0, 0.6), 180)], 70, 0.18, 0.34),
    }
}

fn bank() -> &'static [Vec<u8>; 12] {
    static BANK: OnceLock<[Vec<u8>; 12]> = OnceLock::new();
    BANK.get_or_init(|| {
        use Sound::*;
        [Join, Leave, PeerJoin, PeerLeave, MicMute, MicUnmute, DeafMute, DeafUnmute, WatchStart, WatchStop, Message, Mention].map(build)
    })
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
        let data = &bank()[index(s)];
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
        use Sound::*;
        for s in [Join, Leave, PeerJoin, PeerLeave, MicMute, MicUnmute, DeafMute, DeafUnmute, WatchStart, WatchStop] {
            assert_eq!(bank()[index(s)], build(s), "{s:?} toca o som errado");
        }
    }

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
