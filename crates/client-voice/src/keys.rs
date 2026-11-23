//! Teclas globais (Windows): estado de uma tecla, captura da "próxima tecla" e nomes legíveis.
//! Usa o estado global (GetAsyncKeyState): funciona com o jogo em foco, sem hook nem injeção.
use std::{thread, time::{Duration, Instant}};

/// Tecla padrão do push-to-talk: Ctrl direito.
pub const DEFAULT_PTT_VK: i32 = 0xA3; // VK_RCONTROL

#[cfg(windows)]
extern "system" {
    fn GetAsyncKeyState(vk: i32) -> i16;
}

pub fn key_down(vk: i32) -> bool {
    #[cfg(windows)]
    unsafe {
        GetAsyncKeyState(vk) < 0
    }
    #[cfg(not(windows))]
    {
        let _ = vk;
        false
    }
}

/// Teclas/botões que podem ser escolhidos: botão do meio e laterais do mouse, e o teclado
/// (sem os modificadores genéricos 0x10-0x12, que duplicam as versões esquerda/direita).
fn candidates() -> impl Iterator<Item = i32> {
    (0x04..=0x06).chain((0x08..=0xFE).filter(|v| !matches!(v, 0x10..=0x12)))
}

fn any_down() -> Option<i32> {
    candidates().find(|&v| key_down(v))
}

/// Espera o usuário apertar uma tecla. `Esc` ou o tempo esgotado cancelam (`None`).
/// Antes de escutar, espera soltarem tudo o que já estava apertado.
pub fn wait_for_key(timeout: Duration) -> Option<i32> {
    let start = Instant::now();
    while any_down().is_some() {
        if start.elapsed() > Duration::from_secs(2) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    while start.elapsed() < timeout {
        if let Some(v) = any_down() {
            return if v == 0x1B { None } else { Some(v) };
        }
        thread::sleep(Duration::from_millis(15));
    }
    None
}

/// Nome para mostrar na tela.
pub fn vk_name(vk: i32) -> String {
    let s = match vk {
        0x04 => "Botão do meio",
        0x05 => "Botão lateral 1",
        0x06 => "Botão lateral 2",
        0x08 => "Backspace",
        0x09 => "Tab",
        0x0D => "Enter",
        0x13 => "Pause",
        0x14 => "Caps Lock",
        0x1B => "Esc",
        0x20 => "Espaço",
        0x21 => "Page Up",
        0x22 => "Page Down",
        0x23 => "End",
        0x24 => "Home",
        0x25 => "Seta esquerda",
        0x26 => "Seta acima",
        0x27 => "Seta direita",
        0x28 => "Seta abaixo",
        0x2D => "Insert",
        0x2E => "Delete",
        0x5B => "Windows esquerdo",
        0x5C => "Windows direito",
        0x6A => "Num *",
        0x6B => "Num +",
        0x6D => "Num -",
        0x6E => "Num .",
        0x6F => "Num /",
        0x90 => "Num Lock",
        0x91 => "Scroll Lock",
        0xA0 => "Shift esquerdo",
        0xA1 => "Shift direito",
        0xA2 => "Ctrl esquerdo",
        0xA3 => "Ctrl direito",
        0xA4 => "Alt esquerdo",
        0xA5 => "Alt direito",
        0x30..=0x39 | 0x41..=0x5A => return (vk as u8 as char).to_string(),
        0x60..=0x69 => return format!("Num {}", vk - 0x60),
        0x70..=0x87 => return format!("F{}", vk - 0x6F),
        _ => return format!("Tecla 0x{vk:02X}"),
    };
    s.to_string()
}

// ---------- atalhos combinados (Ctrl + Alt + Shift + Win + tecla) ----------
// Um atalho é um número: os 8 bits de baixo são a tecla principal e os de cima dizem quais
// modificadores precisam estar apertados junto. Números antigos (uma tecla só) continuam valendo.
pub const MOD_CTRL: i32 = 0x100;
pub const MOD_ALT: i32 = 0x200;
pub const MOD_SHIFT: i32 = 0x400;
pub const MOD_WIN: i32 = 0x800;

/// Qual modificador (bit) uma tecla é; 0 se não for modificador.
fn mod_bit(vk: i32) -> i32 {
    match vk {
        0xA2 | 0xA3 | 0x11 => MOD_CTRL,
        0xA4 | 0xA5 | 0x12 => MOD_ALT,
        0xA0 | 0xA1 | 0x10 => MOD_SHIFT,
        0x5B | 0x5C => MOD_WIN,
        _ => 0,
    }
}

/// O modificador (bit) está apertado, em qualquer um dos lados?
fn mod_held(bit: i32) -> bool {
    match bit {
        MOD_CTRL => key_down(0xA2) || key_down(0xA3),
        MOD_ALT => key_down(0xA4) || key_down(0xA5),
        MOD_SHIFT => key_down(0xA0) || key_down(0xA1),
        MOD_WIN => key_down(0x5B) || key_down(0x5C),
        _ => false,
    }
}

/// O atalho está apertado agora (tecla principal e todos os modificadores)?
pub fn chord_down(code: i32) -> bool {
    let main = code & 0xFF;
    if main == 0 || !key_down(main) {
        return false;
    }
    [MOD_CTRL, MOD_ALT, MOD_SHIFT, MOD_WIN].iter().all(|b| code & b == 0 || mod_held(*b))
}

/// Espera o usuário apertar um atalho: uma tecla, ou modificadores + tecla.
/// Só modificadores (ex.: Ctrl direito) viram o atalho quando soltos. `Esc` ou o tempo esgotado cancelam.
pub fn wait_for_chord(timeout: Duration) -> Option<i32> {
    let start = Instant::now();
    while any_down().is_some() {
        if start.elapsed() > Duration::from_secs(2) {
            break;
        }
        thread::sleep(Duration::from_millis(20));
    }
    // últimas teclas modificadoras vistas (para o caso "só modificadores")
    let mut seen_mods: Vec<i32> = Vec::new();
    while start.elapsed() < timeout {
        let down: Vec<i32> = candidates().filter(|&v| key_down(v)).collect();
        if let Some(&main) = down.iter().find(|&&v| mod_bit(v) == 0) {
            if main == 0x1B {
                return None;
            }
            let flags = [MOD_CTRL, MOD_ALT, MOD_SHIFT, MOD_WIN].iter().filter(|b| mod_held(**b)).fold(0, |a, b| a | b);
            return Some(main | flags);
        }
        for v in &down {
            if !seen_mods.contains(v) {
                seen_mods.push(*v);
            }
        }
        if down.is_empty() && !seen_mods.is_empty() {
            // soltou tudo sem apertar tecla comum: o último modificador é a tecla, os outros viram flags
            let main = *seen_mods.last().unwrap();
            let flags = seen_mods.iter().map(|v| mod_bit(*v)).filter(|b| *b != mod_bit(main)).fold(0, |a, b| a | b);
            return Some(main | flags);
        }
        thread::sleep(Duration::from_millis(15));
    }
    None
}

/// Nome do atalho para mostrar: "Ctrl + Alt + V".
pub fn chord_name(code: i32) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (b, n) in [(MOD_CTRL, "Ctrl"), (MOD_ALT, "Alt"), (MOD_SHIFT, "Shift"), (MOD_WIN, "Win")] {
        if code & b != 0 {
            parts.push(n.to_string());
        }
    }
    parts.push(vk_name(code & 0xFF));
    parts.join(" + ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(vk_name(DEFAULT_PTT_VK), "Ctrl direito");
        assert_eq!(vk_name(0x56), "V");
        assert_eq!(vk_name(0x31), "1");
        assert_eq!(vk_name(0x70), "F1");
        assert_eq!(vk_name(0x87), "F24");
        assert_eq!(vk_name(0x65), "Num 5");
        assert_eq!(vk_name(0x05), "Botão lateral 1");
        assert_eq!(vk_name(0xE7), "Tecla 0xE7");
    }

    #[test]
    fn chord_names() {
        assert_eq!(chord_name(0x56), "V");
        assert_eq!(chord_name(0x56 | MOD_CTRL), "Ctrl + V");
        assert_eq!(chord_name(0x56 | MOD_CTRL | MOD_ALT | MOD_SHIFT), "Ctrl + Alt + Shift + V");
        // atalho antigo (uma tecla só) continua valendo
        assert_eq!(chord_name(DEFAULT_PTT_VK), "Ctrl direito");
        assert_eq!(mod_bit(0xA2), MOD_CTRL);
        assert_eq!(mod_bit(0x56), 0);
    }

    #[test]
    fn candidates_skip_generic_modifiers_and_clicks() {
        let c: Vec<i32> = candidates().collect();
        assert!(!c.contains(&0x01) && !c.contains(&0x02));
        assert!(!c.contains(&0x10) && !c.contains(&0x11) && !c.contains(&0x12));
        assert!(c.contains(&0xA3) && c.contains(&0x05));
    }
}
