//! Preferências locais (não sensíveis): `%APPDATA%\Novinho\prefs.json`. Sobrevivem ao logout.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

fn default_vk() -> i32 {
    0xA3 // Ctrl direito
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    /// Push-to-talk ligado?
    #[serde(default)]
    pub ptt: bool,
    /// Tecla do push-to-talk (código virtual de tecla do Windows).
    #[serde(default = "default_vk")]
    pub ptt_vk: i32,
}

impl Default for Prefs {
    fn default() -> Self {
        Self { ptt: false, ptt_vk: default_vk() }
    }
}

impl Prefs {
    /// Lê de um texto JSON; qualquer problema (vazio, corrompido) volta ao padrão.
    pub fn parse(s: &str) -> Prefs {
        serde_json::from_str(s.trim_start_matches('\u{feff}')).unwrap_or_default()
    }
}

fn path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Novinho").join("prefs.json"))
}

pub fn load_prefs() -> Prefs {
    path().and_then(|p| std::fs::read_to_string(p).ok()).map(|s| Prefs::parse(&s)).unwrap_or_default()
}

pub fn save_prefs(p: &Prefs) {
    if let Some(f) = path() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, serde_json::to_string(p).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_roundtrip() {
        assert_eq!(Prefs::default(), Prefs { ptt: false, ptt_vk: 0xA3 });
        let p = Prefs { ptt: true, ptt_vk: 0x56 };
        assert_eq!(Prefs::parse(&serde_json::to_string(&p).unwrap()), p);
    }

    #[test]
    fn corrupt_or_partial_falls_back() {
        assert_eq!(Prefs::parse(""), Prefs::default());
        assert_eq!(Prefs::parse("{{{"), Prefs::default());
        assert_eq!(Prefs::parse(r#"{"ptt":true}"#), Prefs { ptt: true, ptt_vk: 0xA3 });
    }
}
