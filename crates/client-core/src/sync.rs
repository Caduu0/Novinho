//! O que acompanha a conta em qualquer PC. Ficam só no PC: microfone, fone, câmera, tamanho e
//! monitor da janela, tamanho da interface, pasta das Melhorias e a chave de IA.
use std::{collections::BTreeMap, path::PathBuf};

use serde::{Deserialize, Serialize};

use crate::prefs::{Look, Prefs, PromptTpl};

fn on() -> bool {
    true
}

/// Preferências do app que são da conta.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AccountPrefs {
    pub auto_update: bool,
    pub admin_tab_order: Vec<i32>,
    pub admin_tab_hidden: Vec<i32>,
    pub prompt: PromptTpl,
    pub ptt: bool,
    pub ptt_vk: i32,
    pub key_mic: i32,
    pub key_deaf: i32,
    pub key_overlay: i32,
    pub key_leave: i32,
    pub mic_volume: u32,
    pub speaker_volume: u32,
    pub notify_mentions: bool,
    pub notify_messages: bool,
    pub notify_sound: bool,
    pub notify_badge: bool,
    pub notify_popup: bool,
    pub notify_preview: bool,
    /// Só para apps antigos, que exigem o campo; o que vale é `close_to_tray`.
    pub keep_in_tray: bool,
    #[serde(default = "on")]
    pub close_to_tray: bool,
    pub wallpaper_opacity: u8,
    pub keep_volume: bool,
    /// Versão dos padrões impostos (ver `Prefs::force_defaults`); ausente = salvo antes.
    #[serde(default)]
    pub defaults: u8,
    pub sounds_off: u8,
    pub overlay: bool,
    pub overlay_corner: u8,
    pub overlay_opacity: u8,
    pub volumes: BTreeMap<String, u32>,
    pub muted_peers: std::collections::BTreeSet<String>,
    /// Ausente no que foi salvo antes da 0.9.5.
    #[serde(default)]
    pub muted_marks: novinho_proto::MuteMarks,
}

impl AccountPrefs {
    pub fn from_prefs(p: &Prefs) -> Self {
        Self {
            auto_update: p.auto_update,
            admin_tab_order: p.admin_tab_order.clone(),
            admin_tab_hidden: p.admin_tab_hidden.clone(),
            prompt: p.prompt.clone(),
            ptt: p.ptt,
            ptt_vk: p.ptt_vk,
            key_mic: p.key_mic,
            key_deaf: p.key_deaf,
            key_overlay: p.key_overlay,
            key_leave: p.key_leave,
            mic_volume: p.mic_volume,
            speaker_volume: p.speaker_volume,
            notify_mentions: p.notify_mentions,
            notify_messages: p.notify_messages,
            notify_sound: p.notify_sound,
            notify_badge: p.notify_badge,
            notify_popup: p.notify_popup,
            notify_preview: p.notify_preview,
            keep_in_tray: p.keep_in_tray,
            close_to_tray: p.keep_in_tray,
            wallpaper_opacity: p.wallpaper_opacity,
            keep_volume: p.keep_volume,
            defaults: p.defaults,
            sounds_off: p.sounds_off,
            overlay: p.overlay,
            overlay_corner: p.overlay_corner,
            overlay_opacity: p.overlay_opacity,
            // em ordem, para o mesmo conteúdo gerar sempre o mesmo texto
            volumes: p.volumes.iter().map(|(k, v)| (k.clone(), *v)).collect(),
            muted_peers: p.muted_peers.iter().cloned().collect(),
            muted_marks: p.muted_marks.clone(),
        }
    }

    pub fn apply_to(&self, p: &mut Prefs) {
        // salvo antes dos padrões impostos: o que eles ligam fica como está neste PC (ligado)
        let kept = (p.keep_in_tray, p.keep_volume, p.notify_mentions, p.notify_messages, p.notify_sound, p.notify_popup);
        p.auto_update = self.auto_update;
        p.admin_tab_order = self.admin_tab_order.clone();
        p.admin_tab_hidden = self.admin_tab_hidden.clone();
        p.prompt = self.prompt.clone();
        p.ptt = self.ptt;
        p.ptt_vk = self.ptt_vk;
        p.key_mic = self.key_mic;
        p.key_deaf = self.key_deaf;
        p.key_overlay = self.key_overlay;
        p.key_leave = self.key_leave;
        p.mic_volume = self.mic_volume;
        p.speaker_volume = self.speaker_volume;
        p.notify_mentions = self.notify_mentions;
        p.notify_messages = self.notify_messages;
        p.notify_sound = self.notify_sound;
        p.notify_badge = self.notify_badge;
        p.notify_popup = self.notify_popup;
        p.notify_preview = self.notify_preview;
        p.keep_in_tray = self.close_to_tray;
        p.wallpaper_opacity = self.wallpaper_opacity;
        p.keep_volume = self.keep_volume;
        p.sounds_off = self.sounds_off;
        p.overlay = self.overlay;
        p.overlay_corner = self.overlay_corner;
        p.overlay_opacity = self.overlay_opacity;
        p.volumes = self.volumes.iter().map(|(k, v)| (k.clone(), *v)).collect();
        p.muted_peers = self.muted_peers.iter().cloned().collect();
        p.muted_marks = self.muted_marks.clone();
        if self.defaults < crate::prefs::DEFAULTS {
            (p.keep_in_tray, p.keep_volume, p.notify_mentions, p.notify_messages, p.notify_sound, p.notify_popup) = kept;
        }
    }
}

/// Tudo que vai para o servidor num texto só. Os campos da aparência ficam soltos na raiz, como já
/// eram guardados.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    #[serde(flatten)]
    pub look: Look,
    /// Ausente no que foi salvo antes (só a aparência).
    #[serde(default)]
    pub app: Option<AccountPrefs>,
    /// "Abrir junto com o Windows". Nome novo no texto: o que foi salvo desligado de fábrica não vale.
    #[serde(default, rename = "autostart_on")]
    pub autostart: Option<bool>,
}

impl Settings {
    /// O texto que vai para o servidor. O tamanho da interface é de cada PC, então nunca viaja.
    pub fn text(&self) -> String {
        let mut s = self.clone();
        s.look.scale = 100;
        serde_json::to_string(&s).unwrap_or_default()
    }

    /// O que veio do servidor; o que ele ainda não tinha fica como está neste PC.
    pub fn from_server(data: &str, local: &Settings) -> Option<Settings> {
        let mut s: Settings = serde_json::from_str(data).ok()?;
        s.look.scale = local.look.scale;
        s.app = s.app.or_else(|| local.app.clone());
        s.autostart = s.autostart.or(local.autostart);
        Some(s)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Take {
    Same,
    Local,
    Server,
}

/// Quem vale ao entrar. `last` = o que este PC sincronizou por último: se o servidor continua igual
/// a isso, o que mudou foi aqui (app fechado logo depois, sem internet) e este PC é quem manda.
pub fn pick(local: &str, last: Option<&str>, server: Option<&str>) -> Take {
    match server {
        None => Take::Local,
        Some(s) if s == local => Take::Same,
        Some(s) if last == Some(s) => Take::Local,
        Some(_) => Take::Server,
    }
}

/// O que este PC sincronizou por último, de uma conta.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct State {
    pub settings: Option<String>,
    pub files: BTreeMap<String, String>,
}

fn root() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Novinho"))
}

fn stem(username: &str) -> String {
    username.to_lowercase().chars().map(|c| if c.is_alphanumeric() || c == '.' || c == '_' { c } else { '-' }).collect()
}

pub fn load_state(username: &str) -> State {
    root()
        .and_then(|r| std::fs::read_to_string(r.join("sync").join(format!("{}.json", stem(username)))).ok())
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_state(username: &str, state: &State) {
    let Some(dir) = root().map(|r| r.join("sync")) else { return };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join(format!("{}.json", stem(username))), serde_json::to_string(state).unwrap_or_default());
}

/// Onde fica neste PC um arquivo da conta (`wallpaper.jpg`, `wallpaper.c<canal>.jpg`,
/// `message.wav`, `mention.wav`).
pub fn file_path(username: &str, name: &str) -> Option<PathBuf> {
    if !crate::proto::valid_user_file(name) {
        return None;
    }
    let (root, stem) = (root()?, stem(username));
    Some(match name.strip_prefix("wallpaper") {
        Some(rest) => root.join("backgrounds").join(format!("{stem}{rest}")),
        None => root.join("sounds").join(format!("{stem}.{name}")),
    })
}

/// Os arquivos da conta que existem neste PC.
pub fn local_files(username: &str) -> Vec<(String, PathBuf)> {
    let mut names: Vec<String> = ["wallpaper.jpg", "message.wav", "mention.wav"].map(String::from).to_vec();
    let prefix = format!("{}.", stem(username));
    if let Some(dir) = root().map(|r| r.join("backgrounds")) {
        for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            if let Some(rest) = entry.file_name().to_string_lossy().strip_prefix(&prefix) {
                names.push(format!("wallpaper.{rest}"));
            }
        }
    }
    names.sort();
    names.dedup();
    names.into_iter().filter_map(|n| file_path(username, &n).filter(|p| p.is_file()).map(|p| (n, p))).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_wins_on_login() {
        assert_eq!(pick("a", None, None), Take::Local);
        assert_eq!(pick("a", None, Some("a")), Take::Same);
        // PC novo
        assert_eq!(pick("padrao", None, Some("meu")), Take::Server);
        // mudei aqui e não deu tempo de enviar
        assert_eq!(pick("novo", Some("velho"), Some("velho")), Take::Local);
        // mudei em outro PC
        assert_eq!(pick("velho", Some("velho"), Some("novo")), Take::Server);
    }

    #[test]
    fn settings_travel_without_the_devices() {
        let mut a = Prefs { mic: "Mic do PC A".into(), key_mic: 70, notify_messages: true, ..Prefs::default() };
        a.volumes.insert("9".into(), 150);
        let look = Look { scale: 125, ..Look::default() };
        let sent = Settings { look, app: Some(AccountPrefs::from_prefs(&a)), autostart: Some(true) }.text();
        assert!(!sent.contains("Mic do PC A"));
        let local = Settings { look: Look { scale: 90, ..Look::default() }, app: None, autostart: Some(false) };
        let got = Settings::from_server(&sent, &local).unwrap();
        let mut b = Prefs { mic: "Mic do PC B".into(), ..Prefs::default() };
        got.app.as_ref().unwrap().apply_to(&mut b);
        assert_eq!((b.mic.as_str(), b.key_mic, b.notify_messages, b.volumes["9"]), ("Mic do PC B", 70, true, 150));
        assert_eq!((got.look.scale, got.autostart), (90, Some(true)), "o tamanho da interface é o deste PC");
    }

    #[test]
    fn mudo_so_para_mim_viaja_com_o_prazo_e_aceita_o_que_o_app_antigo_salvou() {
        let mut a = Prefs::default();
        a.muted_peers.insert("9".into());
        a.muted_marks.insert("9".into(), (100, 200));
        let mut v = serde_json::to_value(AccountPrefs::from_prefs(&a)).unwrap();
        let mut b = Prefs::default();
        serde_json::from_value::<AccountPrefs>(v.clone()).unwrap().apply_to(&mut b);
        assert_eq!((&b.muted_peers, &b.muted_marks), (&a.muted_peers, &a.muted_marks));
        v.as_object_mut().unwrap().remove("muted_marks");
        serde_json::from_value::<AccountPrefs>(v).unwrap().apply_to(&mut b);
        assert!(b.muted_peers.contains("9") && b.muted_marks.is_empty());
    }

    #[test]
    fn padroes_novos_ligam_para_quem_ja_tinha_conta() {
        let p = Prefs::parse(r#"{"notify_messages":false,"keep_volume":false,"close_to_tray":false,"notify_sound":false}"#);
        assert!(p.notify_messages && p.keep_volume && p.keep_in_tray && p.notify_sound);
        // depois de imposto, vale a escolha da pessoa
        let again = Prefs::parse(&serde_json::to_string(&Prefs { notify_sound: false, ..p }).unwrap());
        assert!(!again.notify_sound);
        // o que o servidor guardava de antes não desliga de novo
        let mut old = AccountPrefs::from_prefs(&Prefs::default());
        (old.defaults, old.notify_messages, old.keep_volume, old.close_to_tray) = (0, false, false, false);
        let mut p = Prefs::default();
        old.apply_to(&mut p);
        assert!(p.notify_messages && p.keep_volume && p.keep_in_tray);
    }

    #[test]
    fn sem_vip_a_aparencia_volta_ao_padrao() {
        let mut look = Look { preset: 3, accent: "#ec4899".into(), accent2: "#112233".into(), corners: 2, font_family: 1, theme: 1, bubbles: true, ..Look::default() };
        // cada permissão segura só a sua parte
        let mut only = look.clone();
        assert!(only.strip_vip(true, false, false, true));
        assert_eq!((only.preset, only.accent.as_str(), only.accent2.as_str(), only.corners, only.font_family), (3, "#ec4899", "", Look::default().corners, 1));
        assert!(look.strip_vip(false, false, false, false));
        assert_eq!(look, Look { theme: 1, bubbles: true, ..Look::default() });
        assert!(!look.strip_vip(false, false, false, false));
        // layout é outra permissão: balões, densidade e tamanhos voltam ao padrão só com ela desligada
        assert!(look.strip_layout());
        assert_eq!(look, Look { theme: 1, ..Look::default() });
        assert!(!look.strip_layout());
    }

    #[test]
    fn old_server_data_keeps_local_preferences() {
        let local = Settings { look: Look::default(), app: Some(AccountPrefs::from_prefs(&Prefs::default())), autostart: Some(false) };
        let got = Settings::from_server(r#"{"theme":1}"#, &local).unwrap();
        assert_eq!(got.look.theme, 1);
        assert_eq!(got.app, local.app);
    }

    #[test]
    fn every_account_has_its_own_files() {
        assert_ne!(stem("a.b"), stem("a_b"));
        assert_eq!(stem("Lia"), "lia");
        assert!(!stem("../x").contains(['/', std::path::MAIN_SEPARATOR]));
    }

    #[test]
    fn only_known_file_names() {
        assert!(file_path("ana", "wallpaper.c12.jpg").is_some());
        assert!(file_path("ana", "../prefs.json").is_none());
        assert!(file_path("ana", "wallpaper.cx.jpg").is_none());
    }
}
