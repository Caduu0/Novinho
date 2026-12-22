//! Aparência da conta: a mesma do app de PC. Fica no servidor em `/me/look` (texto JSON do app);
//! o site lê, muda só os campos dele e devolve o resto intacto. O que é VIP só vale com a permissão.
use std::cell::{Cell, RefCell};

use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};

use crate::state::{sget, sset, theme, Ctx};

pub const DEF_ACCENT: &str = "#f5b324";
/// Cor principal de cada tema VIP (Meia-noite, Floresta, Rosa), como no app de PC.
pub const PRESET_ACCENT: [&str; 3] = ["#6366f1", "#10b981", "#ec4899"];
pub const FONTS: [f64; 4] = [0.9, 1.0, 1.15, 1.3];

/// Nomes e padrões iguais aos do app de PC (client-core/prefs.rs, `Look`).
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    /// 0 escuro, 1 claro, 2 automático.
    pub theme: i64,
    /// 0 padrão, 1 meia-noite, 2 floresta, 3 rosa.
    pub preset: i64,
    pub accent: String,
    pub accent2: String,
    /// 0 retos, 1 normais, 2 redondos.
    pub corners: i64,
    /// 0 compacta, 1 normal, 2 confortável.
    pub density: i64,
    pub font: f64,
    pub bubbles: bool,
    pub hour12: bool,
}

impl Default for Look {
    fn default() -> Self {
        Look { theme: 0, preset: 0, accent: DEF_ACCENT.into(), accent2: String::new(), corners: 1, density: 1, font: 1.0, bubbles: false, hour12: false }
    }
}

fn is_hex(t: &str) -> bool {
    t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|c| c.is_ascii_hexdigit())
}

impl Look {
    /// Lê campo a campo: um valor estranho não derruba os outros.
    pub fn read(m: &Map<String, Value>) -> Look {
        let d = Look::default();
        let n = |k: &str, d: i64, max: i64| m.get(k).and_then(Value::as_i64).filter(|v| (0..=max).contains(v)).unwrap_or(d);
        let s = |k: &str| m.get(k).and_then(Value::as_str).filter(|t| is_hex(t)).map(str::to_lowercase);
        let b = |k: &str| m.get(k).and_then(Value::as_bool).unwrap_or(false);
        Look {
            theme: n("theme", 0, 2),
            preset: n("preset", 0, 3),
            accent: s("accent").unwrap_or(d.accent),
            accent2: s("accent2").unwrap_or_default(),
            corners: n("corners", 1, 2),
            density: n("density", 1, 2),
            font: m.get("font").and_then(Value::as_f64).unwrap_or(1.0).clamp(0.9, 1.3),
            bubbles: b("bubbles"),
            hour12: b("hour12"),
        }
    }

    /// O que não está liberado pelo VIP volta ao padrão (mesma regra do app: `strip_vip` e `strip_layout`).
    pub fn strip(mut self, can: impl Fn(&str) -> bool) -> Look {
        let d = Look::default();
        if !can("vip_themes") {
            self.preset = d.preset;
        }
        if !can("vip_colors") {
            // com um tema VIP liberado, a cor principal é a dele
            if self.preset == d.preset {
                self.accent = d.accent;
            }
            self.accent2 = d.accent2;
        }
        if !can("vip_corners") {
            self.corners = d.corners;
        }
        if !can("vip_layout") {
            self.bubbles = d.bubbles;
            self.density = d.density;
            self.font = d.font;
        }
        self
    }
}

/// A aparência que valeu por último neste aparelho: abre o site já com ela, sem piscar.
pub fn cached() -> Look {
    sget("novinho_look").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Aplica as cores na página e lembra delas para a próxima abertura.
pub fn apply(l: &Look) {
    if let Ok(s) = serde_json::to_string(l) {
        theme(&s);
        sset("novinho_look", &s);
    }
}

fn parse(data: &str) -> Map<String, Value> {
    match serde_json::from_str(data) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

/// Busca a aparência da conta (ao entrar e quando a aba volta a ficar à vista).
pub async fn load(c: Ctx) {
    if let Ok(d) = c.api().look().await {
        // uma mudança feita agora mesmo neste site ainda não chegou lá: não desfaz na tela
        if PENDING.with(|p| p.borrow().is_empty()) {
            let m = parse(&d.data);
            if c.look_raw.with_untracked(|o| *o != m) {
                c.look_raw.set(m);
            }
        }
        c.look_ready.set(true);
    }
}

thread_local! {
    static PENDING: RefCell<Map<String, Value>> = RefCell::new(Map::new());
    static TURN: Cell<u32> = const { Cell::new(0) };
}

/// Muda campos da aparência: vale na hora na tela e, em seguida, na conta.
/// Relê o que está no servidor antes de gravar, para não desfazer o que o app guardou.
pub fn set(c: Ctx, fields: &[(&str, Value)]) {
    c.look_raw.update(|m| fields.iter().for_each(|(k, v)| { m.insert(k.to_string(), v.clone()); }));
    PENDING.with(|p| fields.iter().for_each(|(k, v)| { p.borrow_mut().insert(k.to_string(), v.clone()); }));
    let turn = TURN.with(|t| { t.set(t.get() + 1); t.get() });
    spawn_local(async move {
        TimeoutFuture::new(500).await;
        if TURN.with(|t| t.get()) != turn {
            return; // veio outra mudança logo depois: ela grava tudo junto
        }
        let now = match c.api().look().await {
            Ok(d) => d,
            Err(e) => return c.fail(e),
        };
        let mut m = parse(&now.data);
        let mine = PENDING.with(|p| std::mem::take(&mut *p.borrow_mut()));
        m.extend(mine.clone());
        if let Err(e) = c.api().put_look(&Value::Object(m).to_string()).await {
            // não gravou: guarda para ir junto com a próxima mudança
            PENDING.with(|p| {
                let mut p = p.borrow_mut();
                for (k, v) in mine { p.entry(k).or_insert(v); }
            });
            c.fail(e);
        }
    });
}

/// Escolheu um tema (0 a 2 grátis, 3 a 5 VIP), com as mesmas trocas de cor do app de PC.
pub fn set_theme(c: Ctx, i: usize) {
    if i < 3 {
        let mut f = vec![("theme", json!(i)), ("preset", json!(0))];
        // saiu de um tema VIP sem poder escolher cor: volta ao amarelo padrão
        if !c.perm_now("vip_colors") { f.push(("accent", json!(DEF_ACCENT))) }
        set(c, &f);
    } else {
        set(c, &[("theme", json!(0)), ("preset", json!(i - 2)), ("accent", json!(PRESET_ACCENT[(i - 3).min(2)]))]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn obj(s: &str) -> Map<String, Value> { parse(s) }

    #[test]
    fn vazio_e_o_padrao_do_app() {
        assert_eq!(Look::read(&obj("")), Look::default());
        assert!(!Look::default().bubbles, "o padrão do app é a conversa em lista");
    }

    #[test]
    fn sem_vip_volta_ao_padrao_e_mantem_o_gratis() {
        let l = Look::read(&obj(r##"{"theme":1,"preset":2,"accent":"#10b981","accent2":"#ffffff","corners":2,"density":0,"font":1.3,"bubbles":true,"hour12":true}"##));
        let s = l.clone().strip(|_| false);
        assert_eq!(s, Look { theme: 1, hour12: true, ..Look::default() });
        assert_eq!(l.clone().strip(|_| true), l);
    }

    #[test]
    fn baloes_dependem_so_do_layout() {
        let l = Look::read(&obj(r#"{"bubbles":true}"#));
        assert!(l.clone().strip(|p| p == "vip_layout").bubbles);
        assert!(!l.strip(|p| p != "vip_layout").bubbles);
    }

    #[test]
    fn tema_vip_sem_cores_usa_a_cor_do_tema() {
        let l = Look::read(&obj(r##"{"preset":1,"accent":"#6366f1"}"##));
        assert_eq!(l.strip(|p| p == "vip_themes").accent, "#6366f1");
    }

    #[test]
    fn valor_estranho_nao_derruba_os_outros() {
        let l = Look::read(&obj(r#"{"theme":9,"accent":"azul","bubbles":true,"font":7}"#));
        assert_eq!(l, Look { bubbles: true, font: 1.3, ..Look::default() });
    }
}
