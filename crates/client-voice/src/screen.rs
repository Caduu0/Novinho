//! Presets de qualidade e lista de fontes (janelas/monitores) para compartilhar tela.

use livekit::webrtc::desktop_capturer::{
    DesktopCaptureSourceType, DesktopCapturer, DesktopCapturerOptions,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Res {
    P720,
    P1080,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ShareQuality {
    pub res: Res,
    pub fps: u32,
}

impl Default for ShareQuality {
    fn default() -> Self {
        Self { res: Res::P720, fps: 30 }
    }
}

impl ShareQuality {
    pub fn validate(self) -> Result<Self, String> {
        match self.fps {
            15 | 30 | 60 => Ok(self),
            n => Err(format!("fps invalido: {n}")),
        }
    }
}

/// Tamanho final do vídeo: cabe no limite da resolução, mantém a proporção,
/// dimensões pares e nunca é maior que a fonte.
pub fn target_size(q: ShareQuality, src_w: u32, src_h: u32) -> (u32, u32) {
    let (mw, mh) = match q.res {
        Res::P720 => (1280u64, 720u64),
        Res::P1080 => (1920, 1080),
    };
    let (w, h) = (src_w.max(2) as u64, src_h.max(2) as u64);
    // fator = min(mw/w, mh/h, 1), em ponto fixo
    let (mut nw, mut nh) = (w, h);
    if w > mw || h > mh {
        if mw * h <= mh * w {
            nw = mw;
            nh = h * mw / w;
        } else {
            nh = mh;
            nw = w * mh / h;
        }
    }
    let even = |v: u64| ((v / 2) * 2).max(2) as u32;
    (even(nw), even(nh))
}

pub fn max_bitrate(q: ShareQuality) -> u64 {
    match (q.res, q.fps) {
        (Res::P720, 15) => 1_500_000,
        (Res::P720, 30) => 2_500_000,
        (Res::P720, _) => 4_000_000,
        (Res::P1080, 15) => 2_500_000,
        (Res::P1080, 30) => 4_500_000,
        (Res::P1080, _) => 7_000_000,
    }
}

#[derive(Debug, Clone)]
pub struct SourceInfo {
    pub id: u64,
    pub title: String,
    pub monitor: bool,
}

fn sources(kind: DesktopCaptureSourceType) -> Vec<SourceInfo> {
    let monitor = kind == DesktopCaptureSourceType::Screen;
    let Some(cap) = DesktopCapturer::new(DesktopCapturerOptions::new(kind)) else {
        return Vec::new();
    };
    cap.get_source_list()
        .into_iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let mut title = s.title();
            if monitor {
                if title.trim().is_empty() {
                    title = format!("Tela {}", i + 1);
                }
            } else if title.trim().is_empty()
                || title.trim() == "Novinho"
                || title.to_lowercase().ends_with("novinho.exe")
            {
                return None;
            }
            Some(SourceInfo { id: s.id(), title, monitor })
        })
        .collect()
}

/// (janelas, monitores). A janela do próprio Novinho fica de fora.
pub fn list_sources() -> (Vec<SourceInfo>, Vec<SourceInfo>) {
    (
        sources(DesktopCaptureSourceType::Window),
        sources(DesktopCaptureSourceType::Screen),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn q(res: Res, fps: u32) -> ShareQuality {
        ShareQuality { res, fps }
    }

    #[test]
    fn default_is_720p30() {
        assert_eq!(ShareQuality::default(), q(Res::P720, 30));
    }

    #[test]
    fn rejects_bad_fps() {
        assert!(q(Res::P720, 24).validate().is_err());
        assert!(q(Res::P1080, 60).validate().is_ok());
    }

    #[test]
    fn bitrate_table() {
        assert_eq!(max_bitrate(q(Res::P720, 15)), 1_500_000);
        assert_eq!(max_bitrate(q(Res::P720, 30)), 2_500_000);
        assert_eq!(max_bitrate(q(Res::P720, 60)), 4_000_000);
        assert_eq!(max_bitrate(q(Res::P1080, 15)), 2_500_000);
        assert_eq!(max_bitrate(q(Res::P1080, 30)), 4_500_000);
        assert_eq!(max_bitrate(q(Res::P1080, 60)), 7_000_000);
    }

    #[test]
    fn target_size_keeps_ratio_and_even() {
        assert_eq!(target_size(q(Res::P720, 30), 1920, 1080), (1280, 720));
        assert_eq!(target_size(q(Res::P1080, 30), 3440, 1440), (1920, 803 / 2 * 2));
        assert_eq!(target_size(q(Res::P1080, 30), 800, 600), (800, 600));
        let (w, h) = target_size(q(Res::P720, 30), 1366, 769);
        assert!(w % 2 == 0 && h % 2 == 0 && w <= 1280 && h <= 720);
    }
}
