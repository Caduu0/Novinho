//! Preferências locais (não sensíveis): `%APPDATA%\Novinho\prefs.json`. Sobrevivem ao logout.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

fn yes() -> bool {
    true
}

fn full() -> u8 {
    100
}

/// As quatro partes do prompt da aba Melhorias. Campo vazio usa o texto padrão.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PromptTpl {
    pub prefix: String,
    pub place: String,
    pub item: String,
    pub suffix: String,
}

/// Pasta padrão do projeto para gravar os lotes de melhorias.
pub fn default_improve_path() -> String {
    r"C:\.Projetos\Novinho".to_string()
}

fn default_vk() -> i32 {
    0xA3 // Ctrl direito
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Prefs {
    /// Última versão nova vista no servidor de releases (JSON do manifesto): o pop-up de atualização abre na hora, sem esperar a rede.
    #[serde(default)]
    pub update_cache: String,
    /// Atualizar sozinho ao abrir o app (sem perguntar).
    #[serde(default)]
    pub auto_update: bool,
    /// Ordem das abas do painel admin (ids fixos das abas) e as que estão ocultas.
    #[serde(default)]
    pub admin_tab_order: Vec<i32>,
    #[serde(default)]
    pub admin_tab_hidden: Vec<i32>,
    /// Pasta do projeto onde a aba Melhorias grava os lotes (melhorias/lote-N).
    #[serde(default = "default_improve_path")]
    pub improve_path: String,
    /// Prompt do assistente editado pela pessoa (vazio = padrão).
    #[serde(default)]
    pub prompt: PromptTpl,
    /// Push-to-talk ligado?
    #[serde(default)]
    pub ptt: bool,
    /// Tecla do push-to-talk (código virtual de tecla do Windows).
    #[serde(default = "default_vk")]
    pub ptt_vk: i32,
    /// Nome do microfone escolhido ("" = padrão do Windows).
    #[serde(default)]
    pub mic: String,
    /// Nome da saída (fone/caixa) escolhida ("" = padrão do Windows).
    #[serde(default)]
    pub speaker: String,
    /// Atalhos globais (código virtual de tecla; 0 = sem atalho): mutar o microfone, o fone e o overlay.
    #[serde(default)]
    pub key_mic: i32,
    #[serde(default)]
    pub key_deaf: i32,
    #[serde(default)]
    pub key_overlay: i32,
    /// Atalho global para sair da call (0 = sem atalho).
    #[serde(default)]
    pub key_leave: i32,
    /// Volume do meu microfone em % (0 a 200).
    #[serde(default = "mic_default")]
    pub mic_volume: u32,
    /// Volume geral de tudo que eu ouço em % (0 a 300; padrão 70).
    #[serde(default = "speaker_default")]
    pub speaker_volume: u32,
    /// Aviso do Windows quando me mencionam / a cada mensagem nova.
    #[serde(default = "yes")]
    pub notify_mentions: bool,
    #[serde(default = "yes")]
    pub notify_messages: bool,
    /// Detalhes do aviso (só valem com o app fora de foco): tocar som, bolinha no ícone da barra de
    /// tarefas, aviso no canto da tela e se esse aviso mostra o texto da mensagem.
    /// Câmera escolhida ("" = a primeira que o Windows achar).
    #[serde(default)]
    pub camera: String,
    /// O X manda o Novinho para a bandeja (segue aberto, sem janela) em vez de fechar.
    /// Gravado com nome novo: quem tinha o antigo (desligado de fábrica) passa a ligado uma vez.
    #[serde(default = "yes", rename = "close_to_tray")]
    pub keep_in_tray: bool,
    /// Onde a janela estava ao fechar: (esquerda, topo, direita, base, maximizada).
    #[serde(default)]
    pub win_place: Option<(i32, i32, i32, i32, bool)>,
    /// Até onde cada conta leu cada canal ("conta:canal" → id da mensagem).
    #[serde(default)]
    pub last_read: std::collections::HashMap<String, i64>,
    /// Opacidade da foto do plano de fundo, em % (10 a 100).
    #[serde(default = "full")]
    pub wallpaper_opacity: u8,
    #[serde(default = "yes")]
    pub notify_sound: bool,
    #[serde(default = "yes")]
    pub notify_badge: bool,
    #[serde(default = "yes")]
    pub notify_popup: bool,
    #[serde(default = "yes")]
    pub notify_preview: bool,
    /// Não deixar o Windows abaixar o volume do PC na call; `ducking_before` guarda o que estava
    /// configurado antes de o app mudar (-1 = não existia).
    #[serde(default = "yes")]
    pub keep_volume: bool,
    #[serde(default)]
    pub ducking_before: Option<i64>,
    /// Sons desligados (bits: 1 você entra/sai, 2 outra pessoa entra/sai, 4 mic, 8 fone, 16 assistindo). 0 = tudo ligado.

    #[serde(default)]
    pub sounds_off: u8,
    /// Sons desligados um a um (bit = posição na tela). `None` = ainda vale `sounds_off`.
    #[serde(default)]
    pub sounds_muted: Option<u16>,
    /// Versão dos padrões já impostos (ver `force_defaults`).
    #[serde(default)]
    pub defaults: u8,
    /// "Abrir junto com o Windows" já foi ligado uma vez neste PC (depois vale a escolha da pessoa).
    #[serde(default)]
    pub autostart_set: bool,
    /// Timbre escolhido para cada som (mesma ordem da tela; ausente = o primeiro).
    #[serde(default)]
    pub sound_variants: Vec<u8>,
    /// Tamanho (largura, altura) que a pessoa deu a cada janela.
    #[serde(default)]
    pub window_sizes: std::collections::BTreeMap<String, (u32, u32)>,
    /// Blocos da visão geral do admin, na ordem: (qual, largura, altura). Vazio = padrão.
    #[serde(default)]
    pub overview_blocks: Vec<(u8, u8, u8)>,
    /// Finura da grade da visão geral (1 a 3): a altura dos blocos é contada em passos menores.
    #[serde(default = "grid_one")]
    pub overview_grid: u8,
    /// Overlay da call por cima dos jogos.
    #[serde(default = "yes")]
    pub overlay: bool,
    /// Canto do overlay: 0 sup. esquerdo, 1 sup. direito, 2 inf. esquerdo, 3 inf. direito.
    #[serde(default)]
    pub overlay_corner: u8,
    /// Opacidade do overlay em % (0 a 100).
    #[serde(default = "full")]
    pub overlay_opacity: u8,
    /// Volume pessoal de cada pessoa na call (id do usuário → %, 0 a 300; ausente = 100).
    #[serde(default)]
    pub volumes: std::collections::HashMap<String, u32>,
    /// Pessoas silenciadas só para mim (ids dos usuários); o volume guardado em `volumes` volta ao desfazer.
    #[serde(default)]
    pub muted_peers: std::collections::HashSet<String>,
    /// Em que estadia na call cada um foi silenciado: passou de 5 minutos fora, o mudo acaba.
    #[serde(default)]
    pub muted_marks: novinho_proto::MuteMarks,
    /// De qual conta são as preferências deste PC (a última que sincronizou).
    #[serde(default)]
    pub sync_owner: String,
}


impl Default for Prefs {
    fn default() -> Self {
        Self { camera: String::new(), keep_in_tray: true, win_place: None, last_read: Default::default(), wallpaper_opacity: 100, notify_sound: true, notify_badge: true, notify_popup: true, notify_preview: true, notify_mentions: true, notify_messages: true, keep_volume: true, ducking_before: None, update_cache: String::new(), auto_update: false,
 admin_tab_order: Vec::new(), admin_tab_hidden: Vec::new(), improve_path: default_improve_path(), prompt: Default::default(), ptt: false, ptt_vk: default_vk(), mic: String::new(), speaker: String::new(), key_mic: 0, key_deaf: 0, key_overlay: 0, key_leave: 0, sounds_off: 0, sounds_muted: None, sound_variants: Vec::new(), autostart_set: false, defaults: DEFAULTS, window_sizes: Default::default(), overview_blocks: Vec::new(), overview_grid: 1, mic_volume: 100, speaker_volume: 70, overlay: true, overlay_corner: 0, overlay_opacity: 100, volumes: Default::default(), muted_peers: Default::default(), muted_marks: Default::default(), sync_owner: String::new() }
    }
}

/// Sobe quando um padrão novo deve ligar de novo para todos, mesmo quem tinha desligado.
pub const DEFAULTS: u8 = 1;

impl Look {
    /// O que não está liberado pelo VIP volta ao padrão. Diz se mudou algo.
    pub fn strip_vip(&mut self, themes: bool, colors: bool, corners: bool, font: bool) -> bool {
        let d = Look::default();
        let before = self.clone();
        if !themes {
            self.preset = d.preset;
        }
        if !colors {
            // com um tema VIP liberado, a cor principal é a dele
            if self.preset == d.preset {
                self.accent = d.accent;
            }
            self.accent2 = d.accent2;
        }
        if !corners {
            self.corners = d.corners;
        }
        if !font {
            self.font_family = d.font_family;
        }
        *self != before
    }

    /// Sem o VIP "Layout": mensagens, densidade, tamanho da fonte e da interface voltam ao padrão.
    pub fn strip_layout(&mut self) -> bool {
        let d = Look::default();
        let before = self.clone();
        self.bubbles = d.bubbles;
        self.density = d.density;
        self.font = d.font;
        self.scale = d.scale;
        *self != before
    }
}

impl Prefs {
    fn force_defaults(&mut self) {
        if self.defaults >= DEFAULTS {
            return;
        }
        self.keep_in_tray = true;
        self.keep_volume = true;
        self.notify_mentions = true;
        self.notify_messages = true;
        self.notify_sound = true;
        self.notify_popup = true;
        self.defaults = DEFAULTS;
    }

    /// Lê de um texto JSON; qualquer problema (vazio, corrompido) volta ao padrão.
    pub fn parse(s: &str) -> Prefs {
        let mut p = Prefs::read(s);
        p.force_defaults();
        p
    }

    fn read(s: &str) -> Prefs {
        serde_json::from_str(s.trim_start_matches('\u{feff}')).unwrap_or_default()
    }
}

fn mic_default() -> u32 {
    100
}

fn speaker_default() -> u32 {
    70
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

/// Aparência de UM usuário (guardada por nome de usuário, neste computador).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Look {
    /// 0 escuro, 1 claro, 2 automático.
    #[serde(default)]
    pub theme: i32,
    /// 0 compacta, 1 normal, 2 confortável.
    #[serde(default = "one")]
    pub density: i32,
    /// Escala do texto (0.9 a 1.3).
    #[serde(default = "onef")]
    pub font: f32,
    /// Escala da interface em % (90 a 150).
    #[serde(default = "hundred")]
    pub scale: i32,
    /// Cor principal "#rrggbb".
    #[serde(default = "accent")]
    pub accent: String,
    /// 0 padrão, 1 meia-noite, 2 floresta, 3 rosa.
    #[serde(default)]
    pub preset: i32,
    /// 0 retos, 1 normais, 2 redondos.
    #[serde(default = "one")]
    pub corners: i32,
    /// Segunda cor do degradê "#rrggbb" (vazio = automática).
    #[serde(default)]
    pub accent2: String,
    #[serde(default)]
    pub square_avatar: bool,
    #[serde(default)]
    pub bubbles: bool,
    #[serde(default)]
    pub hour12: bool,
    #[serde(default)]
    pub font_family: i32,
    /// Largura das barras laterais (antes da escala).
    #[serde(default = "side_chan")]
    pub chan_w: i32,
    #[serde(default = "side")]
    pub mem_w: i32,
    #[serde(default)]
    pub chan_hidden: bool,
    /// usuário → apelido que só eu vejo
    #[serde(default)]
    pub nicks: std::collections::BTreeMap<String, String>,
}

fn side() -> i32 {
    240
}
/// Coluna de canais: mais larga no visual novo (cabem os botões do cartão da call).
fn side_chan() -> i32 {
    272
}


fn one() -> i32 {
    1
}
fn grid_one() -> u8 {
    1
}
fn onef() -> f32 {
    1.0
}
fn hundred() -> i32 {
    100
}
fn accent() -> String {
    "#f5b324".into()
}

impl Default for Look {
    fn default() -> Self {
        Self {
            theme: 0,
            density: 1,
            font: 1.0,
            scale: 100,
            accent: accent(),
            preset: 0,
            corners: 1,
            accent2: String::new(),
            square_avatar: false,
            bubbles: false,
            hour12: false,
            font_family: 0,
            chan_w: side_chan(),
            mem_w: side(),
            chan_hidden: false,
            nicks: Default::default(),
        }
    }
}

fn looks_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Novinho").join("appearance.json"))
}

fn read_looks() -> std::collections::BTreeMap<String, Look> {
    looks_path()
        .and_then(|p| std::fs::read_to_string(p).ok())
        .and_then(|s| serde_json::from_str(s.trim_start_matches('\u{feff}')).ok())
        .unwrap_or_default()
}

pub fn load_look(username: &str) -> Look {
    read_looks().remove(&username.to_lowercase()).unwrap_or_default()
}

pub fn save_look(username: &str, look: &Look) {
    let mut all = read_looks();
    all.insert(username.to_lowercase(), look.clone());
    if let Some(f) = looks_path() {
        if let Some(dir) = f.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(f, serde_json::to_string(&all).unwrap_or_default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_roundtrip() {
        assert_eq!(Prefs::default(), Prefs { ptt: false, ptt_vk: 0xA3, ..Prefs::default() });
        let p = Prefs { ptt: true, ptt_vk: 0x56, mic: "Headset".into(), speaker: "Caixas".into(), ..Prefs::default() };
        assert_eq!(Prefs::parse(&serde_json::to_string(&p).unwrap()), p);
    }

    #[test]
    fn corrupt_or_partial_falls_back() {
        assert_eq!(Prefs::parse(""), Prefs::default());
        assert_eq!(Prefs::parse("{{{"), Prefs::default());
        assert_eq!(Prefs::parse(r#"{"ptt":true}"#), Prefs { ptt: true, ptt_vk: 0xA3, ..Prefs::default() });
    }
}
