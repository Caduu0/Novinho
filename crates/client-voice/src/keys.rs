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
    fn candidates_skip_generic_modifiers_and_clicks() {
        let c: Vec<i32> = candidates().collect();
        assert!(!c.contains(&0x01) && !c.contains(&0x02));
        assert!(!c.contains(&0x10) && !c.contains(&0x11) && !c.contains(&0x12));
        assert!(c.contains(&0xA3) && c.contains(&0x05));
    }
}
