//! Mouse e teclado de quem controla este PC (SendInput), e o que o "administrador" precisa.
//! O Windows não deixa um programa comum mexer em janelas de administrador: para isso o Novinho
//! tem de ter sido aberto como administrador.
use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        OnceLock,
    },
    time::Instant,
};

use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, LPARAM, LRESULT, POINT, WPARAM},
    Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY},
    System::Threading::{GetCurrentProcess, OpenProcessToken},
    UI::{
        Input::KeyboardAndMouse::{
            SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP,
            KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
            MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP,
            MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEINPUT,
        },
        HiDpi::{SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2},
        Shell::ShellExecuteW,
        WindowsAndMessaging::{
            CallNextHookEx, GetCursorPos, GetMessageW, GetSystemMetrics, KillTimer, SetCursorPos, SetTimer, SetWindowsHookExW,
            UnhookWindowsHookEx, KBDLLHOOKSTRUCT, LLKHF_INJECTED, LLKHF_LOWER_IL_INJECTED, LLMHF_INJECTED, LLMHF_LOWER_IL_INJECTED, MSG,
            MSLLHOOKSTRUCT, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNORMAL, WH_KEYBOARD_LL,
            WH_MOUSE_LL, WM_MOUSEMOVE,
        },
    },
};

/// Quem é dono do PC manda: mexeu no mouse ou no teclado dele, o outro espera este tempo.
const OWNER_HOLD_MS: u64 = 2000;

/// Quando o dono usou o mouse ou o teclado pela última vez (ms desde que o app abriu; 0 = nunca).
static OWNER_AT: AtomicU64 = AtomicU64::new(0);

fn now_ms() -> u64 {
    static START: OnceLock<Instant> = OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

fn held_back(owner_at: u64, now: u64) -> bool {
    owner_at != 0 && now.saturating_sub(owner_at) < OWNER_HOLD_MS
}

/// O dono está usando o PC agora?
pub fn owner_busy() -> bool {
    held_back(OWNER_AT.load(Ordering::Relaxed), now_ms())
}

/// Quanto o ponteiro precisa andar (em pixels) para contar como o dono mexendo no mouse.
/// Mouses e drivers que mandam "tremidinhas" sem ninguém tocar não podem travar o controle remoto.
const OWNER_MOVE_PX: i32 = 6;
/// Última posição do mouse vista pelo gancho (x, y); só a thread dos ganchos mexe.
static LAST_POS: std::sync::Mutex<Option<(i32, i32)>> = std::sync::Mutex::new(None);

/// O movimento de `from` para `to` é grande o bastante para ser uma pessoa?
fn real_move(from: Option<(i32, i32)>, to: (i32, i32)) -> bool {
    match from {
        None => false,
        Some((x, y)) => (to.0 - x).abs() >= OWNER_MOVE_PX || (to.1 - y).abs() >= OWNER_MOVE_PX,
    }
}

// o que o próprio Novinho injeta vem marcado; só o que é do aparelho conta
unsafe extern "system" fn on_mouse(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        let m = &*(lparam as *const MSLLHOOKSTRUCT);
        if m.flags & (LLMHF_INJECTED | LLMHF_LOWER_IL_INJECTED) != 0 {
            // o ponteiro que o outro PC levou para longe vira a nova referência (senão o 1º tremor contaria como o dono)
            if wparam as u32 == WM_MOUSEMOVE {
                *LAST_POS.lock().unwrap() = Some((m.pt.x, m.pt.y));
            }
        } else {
            if wparam as u32 == WM_MOUSEMOVE {
                // só conta se o ponteiro andou de verdade; ao parar, a referência é refeita
                let mut last = LAST_POS.lock().unwrap();
                let here = (m.pt.x, m.pt.y);
                if real_move(*last, here) {
                    OWNER_AT.store(now_ms(), Ordering::Relaxed);
                    *last = Some(here);
                } else if last.is_none() {
                    *last = Some(here);
                }
            } else {
                // clique ou roda: sempre é a pessoa
                OWNER_AT.store(now_ms(), Ordering::Relaxed);
            }
        }
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

unsafe extern "system" fn on_key(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 && (*(lparam as *const KBDLLHOOKSTRUCT)).flags & (LLKHF_INJECTED | LLKHF_LOWER_IL_INJECTED) == 0 {
        OWNER_AT.store(now_ms(), Ordering::Relaxed);
    }
    CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam)
}

/// Vigia o mouse e o teclado do dono até `stop`; `changed` avisa quando ele assume ou larga.
/// Ocupa a thread que chamar (os ganchos do Windows precisam dela lendo mensagens).
pub fn watch_owner(stop: &AtomicBool, mut changed: impl FnMut(bool)) {
    OWNER_AT.store(0, Ordering::Relaxed);
    *LAST_POS.lock().unwrap() = None;
    unsafe {
        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(on_mouse), std::ptr::null_mut(), 0);
        let keys = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), std::ptr::null_mut(), 0);
        let timer = SetTimer(std::ptr::null_mut(), 0, 100, None);
        let mut msg: MSG = std::mem::zeroed();
        let mut was = false;
        while !stop.load(Ordering::SeqCst) && GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
            let busy = owner_busy();
            if busy != was {
                was = busy;
                changed(busy);
            }
        }
        KillTimer(std::ptr::null_mut(), timer);
        UnhookWindowsHookEx(mouse);
        UnhookWindowsHookEx(keys);
    }
}

/// O que está apertado por causa do outro PC: solta tudo ao pausar ou encerrar, senão um Ctrl fica preso.
#[derive(Default)]
pub struct Held {
    keys: HashSet<(u16, bool)>,
    buttons: HashSet<u8>,
}

impl Held {
    pub fn key(&mut self, scan: u16, extended: bool, down: bool) {
        if down {
            self.keys.insert((scan, extended));
        } else {
            self.keys.remove(&(scan, extended));
        }
        send_key(scan, extended, down);
    }

    /// 0 esquerdo, 1 direito, 2 do meio.
    pub fn button(&mut self, button: u8, down: bool) {
        let flag = match (button, down) {
            (0, true) => MOUSEEVENTF_LEFTDOWN,
            (0, false) => MOUSEEVENTF_LEFTUP,
            (1, true) => MOUSEEVENTF_RIGHTDOWN,
            (1, false) => MOUSEEVENTF_RIGHTUP,
            (2, true) => MOUSEEVENTF_MIDDLEDOWN,
            (2, false) => MOUSEEVENTF_MIDDLEUP,
            _ => return,
        };
        if down {
            self.buttons.insert(button);
        } else {
            self.buttons.remove(&button);
        }
        send_mouse(0, 0, 0, flag);
    }

    pub fn release_all(&mut self) {
        for (scan, extended) in std::mem::take(&mut self.keys) {
            send_key(scan, extended, false);
        }
        for b in std::mem::take(&mut self.buttons) {
            self.button(b, false);
        }
    }
}

/// Pixel da tela (coordenadas da área de trabalho virtual) para onde `x`/`y` (0 a 1) apontam em `rect`.
fn pixel(rect: (i32, i32, i32, i32), x: f32, y: f32) -> (i32, i32) {
    let (left, top, w, h) = rect;
    let one = |start: i32, size: i32, at: f32| start + (f64::from(at.clamp(0.0, 1.0)) * f64::from((size - 1).max(0))).round() as i32;
    (one(left, w, x), one(top, h, y))
}

/// Ponto da tela mostrada na escala do SendInput (0 a 65535 sobre a área de trabalho virtual).
/// `desktop` = (esquerda, topo, largura, altura) da área virtual: com uma tela à esquerda ou acima da
/// principal, a esquerda/topo são negativos e precisam ser descontados.
fn absolute(rect: (i32, i32, i32, i32), x: f32, y: f32, desktop: (i32, i32, i32, i32)) -> (i32, i32) {
    let (px, py) = pixel(rect, x, y);
    let one = |p: i32, origin: i32, total: i32| (f64::from(p - origin) * 65535.0 / f64::from((total - 1).max(1))).round().clamp(0.0, 65535.0) as i32;
    (one(px, desktop.0, desktop.2), one(py, desktop.1, desktop.3))
}

/// O Novinho precisa enxergar os pixels de verdade (e não os "ampliados" do Windows), senão o mouse cai fora do lugar.
pub fn ensure_dpi_aware() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    // se o app já nasceu consciente, o Windows só recusa a segunda chamada
    ONCE.call_once(|| unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    });
}

pub fn mouse_to(rect: (i32, i32, i32, i32), x: f32, y: f32) {
    if rect.2 <= 0 || rect.3 <= 0 {
        return;
    }
    ensure_dpi_aware();
    let desktop = unsafe {
        (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    };
    let (ax, ay) = absolute(rect, x, y, desktop);
    send_mouse(ax, ay, 0, MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK);
    // confere onde o ponteiro foi parar; se o Windows (ou um driver) o pôs em outro lugar, põe à força
    let (tx, ty) = pixel(rect, x, y);
    unsafe {
        let mut at = POINT { x: 0, y: 0 };
        if GetCursorPos(&mut at) == 0 || (at.x - tx).abs() > 3 || (at.y - ty).abs() > 3 {
            SetCursorPos(tx, ty);
        }
    }
}

/// Anda o mouse a partir de onde está (jogos ignoram a posição absoluta).
pub fn mouse_by(dx: i32, dy: i32) {
    send_mouse(dx.clamp(-2000, 2000), dy.clamp(-2000, 2000), 0, MOUSEEVENTF_MOVE);
}

pub fn wheel(dx: i32, dy: i32) {
    if dy != 0 {
        send_mouse(0, 0, dy.clamp(-1200, 1200), MOUSEEVENTF_WHEEL);
    }
    if dx != 0 {
        send_mouse(0, 0, dx.clamp(-1200, 1200), MOUSEEVENTF_HWHEEL);
    }
}

fn send(input: INPUT) {
    unsafe {
        SendInput(1, &input, std::mem::size_of::<INPUT>() as i32);
    }
}

fn send_mouse(dx: i32, dy: i32, data: i32, flags: u32) {
    let mi = MOUSEINPUT { dx, dy, mouseData: data as u32, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    send(INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi } });
}

fn send_key(scan: u16, extended: bool, down: bool) {
    let flags = KEYEVENTF_SCANCODE | if extended { KEYEVENTF_EXTENDEDKEY } else { 0 } | if down { 0 } else { KEYEVENTF_KEYUP };
    let ki = KEYBDINPUT { wVk: 0, wScan: scan, dwFlags: flags, time: 0, dwExtraInfo: 0 };
    send(INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki } });
}

/// Este Novinho está aberto como administrador?
pub fn elevated() -> bool {
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return false;
        }
        let mut info = TOKEN_ELEVATION { TokenIsElevated: 0 };
        let mut len = 0u32;
        let size = std::mem::size_of::<TOKEN_ELEVATION>() as u32;
        let ok = GetTokenInformation(token, TokenElevation, (&mut info as *mut TOKEN_ELEVATION).cast(), size, &mut len);
        CloseHandle(token);
        ok != 0 && info.TokenIsElevated != 0
    }
}

/// Abre outro Novinho como administrador (o Windows pergunta antes). `false` = a pessoa disse não.
pub fn relaunch_elevated() -> bool {
    use std::os::windows::ffi::OsStrExt;
    let wide = |s: &std::ffi::OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
    let Ok(exe) = std::env::current_exe() else { return false };
    let verb = wide("runas".as_ref());
    let file = wide(exe.as_os_str());
    let args = wide(format!("--remoto --esperar={}", std::process::id()).as_ref());
    let rc = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), args.as_ptr(), std::ptr::null(), SW_SHOWNORMAL) };
    rc as isize > 32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn o_dono_segura_o_controle_por_dois_segundos() {
        assert!(!held_back(0, 10));
        assert!(held_back(5_000, 5_000));
        assert!(held_back(5_000, 6_999));
        assert!(!held_back(5_000, 7_000));
    }

    #[test]
    fn canto_da_segunda_tela_cai_no_lugar_certo() {
        // duas telas 1920x1080 lado a lado; a mostrada é a da direita
        let rect = (1920, 0, 1920, 1080);
        assert_eq!(absolute(rect, 1.0, 1.0, (0, 0, 3840, 1080)), (65535, 65535));
        let (x, y) = absolute(rect, 0.0, 0.0, (0, 0, 3840, 1080));
        assert_eq!(y, 0);
        assert!((x - 32776).abs() <= 1, "{x}");
        // fora da imagem não sai da tela
        assert_eq!(absolute(rect, 2.0, -1.0, (0, 0, 3840, 1080)), (65535, 0));
    }

    #[test]
    fn tela_a_esquerda_da_principal_tem_origem_negativa() {
        // a área virtual começa em -1920: o canto da tela da esquerda é o ponto 0
        let left = (-1920, 0, 1920, 1080);
        assert_eq!(absolute(left, 0.0, 0.0, (-1920, 0, 3840, 1080)), (0, 0));
        assert_eq!(absolute((0, 0, 1920, 1080), 1.0, 1.0, (-1920, 0, 3840, 1080)), (65535, 65535));
        // tela principal à direita: o meio dela fica na metade certa
        let (x, _) = absolute((0, 0, 1920, 1080), 0.0, 0.0, (-1920, 0, 3840, 1080));
        assert!((x - 32776).abs() <= 1, "{x}");
        assert_eq!(pixel(left, 0.0, 0.0), (-1920, 0));
        assert_eq!(pixel(left, 1.0, 1.0), (-1, 1079));
    }

    #[test]
    fn tremidinha_do_mouse_nao_conta_como_o_dono() {
        assert!(!real_move(None, (10, 10)));
        assert!(!real_move(Some((10, 10)), (12, 11)));
        assert!(real_move(Some((10, 10)), (20, 10)));
    }
}
