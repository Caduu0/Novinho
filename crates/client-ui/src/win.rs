//! Janela sem borda: arrastar, redimensionar e botões, via winit.
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};

use slint::winit_030::{winit, WinitWindowAccessor};

use winit::window::ResizeDirection;

pub fn begin_drag(w: &slint::Window) {
    w.with_winit_window(|ww| {
        let _ = ww.drag_window();
    });
}

/// 0=N 1=S 2=E 3=W 4=NE 5=NW 6=SE 7=SW
pub fn begin_resize(w: &slint::Window, edge: i32) {
    let dir = match edge {
        0 => ResizeDirection::North,
        1 => ResizeDirection::South,
        2 => ResizeDirection::East,
        3 => ResizeDirection::West,
        4 => ResizeDirection::NorthEast,
        5 => ResizeDirection::NorthWest,
        6 => ResizeDirection::SouthEast,
        _ => ResizeDirection::SouthWest,
    };
    w.with_winit_window(|ww| {
        let _ = ww.drag_resize_window(dir);
    });
}

type Hook = Box<dyn Fn() + Send + Sync>;
static ON_SESSION_END: std::sync::OnceLock<Hook> = std::sync::OnceLock::new();

/// O que fazer quando o Windows está desligando, reiniciando ou saindo da conta (o programa é
/// encerrado sem passar pelo X).
pub fn on_session_end(hook: impl Fn() + Send + Sync + 'static) {
    let _ = ON_SESSION_END.set(Box::new(hook));
}

fn watch_session_end(hwnd: isize) {
    use windows_sys::Win32::{
        Foundation::{HWND, LPARAM, LRESULT, WPARAM},
        UI::{
            Shell::{DefSubclassProc, SetWindowSubclass},
            WindowsAndMessaging::WM_ENDSESSION,
        },
    };
    unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM, _id: usize, _data: usize) -> LRESULT {
        // wParam diferente de zero: a sessão vai mesmo terminar (não foi cancelada)
        if msg == WM_ENDSESSION && w != 0 {
            if let Some(hook) = ON_SESSION_END.get() {
                hook();
            }
        }
        unsafe { DefSubclassProc(h, msg, w, l) }
    }
    unsafe { SetWindowSubclass(hwnd as HWND, Some(proc), 1, 0) };
}

/// Cantos arredondados (estilo Windows 11) na janela sem borda. Só vale depois da janela aparecer.
pub fn round_corners(w: &slint::Window) {
    use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    w.with_winit_window(|ww| {
        if let Ok(h) = ww.window_handle() {
            if let RawWindowHandle::Win32(x) = h.as_raw() {
                MAIN_HWND.store(x.hwnd.get(), Ordering::SeqCst);
                watch_session_end(x.hwnd.get());

                // DWMWA_WINDOW_CORNER_PREFERENCE (33) = DWMWCP_ROUND (2)
                let pref: i32 = 2;
                unsafe {
                    windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(
                        x.hwnd.get() as *mut core::ffi::c_void,
                        33,
                        &pref as *const i32 as *const core::ffi::c_void,
                        4,
                    );
                }
            }
        }
    });
}

/// A janela da frente é deste app?
pub fn app_in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    let mut pid = 0u32;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), &mut pid) };
    pid == std::process::id()
}

/// A janela principal do Novinho está na frente? (janelas do Windows, como "Abrir arquivo", não contam)
pub fn main_in_front() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let h = MAIN_HWND.load(Ordering::SeqCst);
    h != 0 && unsafe { GetForegroundWindow() } as isize == h
}

/// Janela principal (guardada quando aparece): o aviso do Windows precisa de uma.
static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
static NOTICE: AtomicU64 = AtomicU64::new(0);

fn copy_wide(dest: &mut [u16], text: &str) {
    let mut n = 0;
    for unit in text.encode_utf16().take(dest.len() - 1) {
        dest[n] = unit;
        n += 1;
    }
    dest[n] = 0;
}

/// Aviso do Windows (aparece no canto da tela e na central de notificações). Usa um ícone
/// temporário na bandeja, que some alguns segundos depois.
pub fn notify(title: &str, text: &str) {
    use windows_sys::Win32::{
        System::LibraryLoader::GetModuleHandleW,
        UI::{
            Shell::{Shell_NotifyIconW, NIF_ICON, NIF_INFO, NIF_TIP, NIIF_USER, NIM_ADD, NIM_DELETE, NIM_MODIFY, NOTIFYICONDATAW},
            WindowsAndMessaging::{LoadIconW, IDI_APPLICATION},
        },
    };
    let hwnd = MAIN_HWND.load(Ordering::SeqCst);
    if hwnd == 0 {
        return;
    }
    let mut data: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
    data.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
    data.hWnd = hwnd as *mut core::ffi::c_void;
    data.uID = 1;
    // ícone do próprio .exe (recurso 1); sem ele, o ícone padrão de programa
    data.hIcon = unsafe { LoadIconW(GetModuleHandleW(std::ptr::null()), 1 as *const u16) };
    if data.hIcon.is_null() {
        data.hIcon = unsafe { LoadIconW(std::ptr::null_mut(), IDI_APPLICATION) };
    }
    data.uFlags = NIF_ICON | NIF_TIP;
    copy_wide(&mut data.szTip, "Novinho");
    unsafe { Shell_NotifyIconW(NIM_ADD, &data) };
    data.uFlags |= NIF_INFO;
    data.dwInfoFlags = NIIF_USER;
    copy_wide(&mut data.szInfoTitle, title);
    // o Windows esconde o aviso se o texto vier vazio
    copy_wide(&mut data.szInfo, if text.trim().is_empty() { "(sem texto)" } else { text });
    unsafe { Shell_NotifyIconW(NIM_MODIFY, &data) };
    let this = NOTICE.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(10));
        // um aviso mais novo continua usando o ícone
        if NOTICE.load(Ordering::SeqCst) != this {
            return;
        }
        let mut gone: NOTIFYICONDATAW = unsafe { std::mem::zeroed() };
        gone.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as u32;
        gone.hWnd = hwnd as *mut core::ffi::c_void;
        gone.uID = 1;
        unsafe { Shell_NotifyIconW(NIM_DELETE, &gone) };
    });
}

const DUCK_KEY: &str = "Software\\Microsoft\\Multimedia\\Audio\0";
const DUCK_VALUE: &str = "UserDuckingPreference\0";

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().collect()
}

/// O que o Windows faz com os outros sons quando há uma chamada (`None` = nunca foi configurado).
pub fn ducking_preference() -> Option<u32> {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let (key, value) = (wide(DUCK_KEY), wide(DUCK_VALUE));
    let (mut data, mut size) = (0u32, 4u32);
    let r = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), &mut data as *mut u32 as *mut _, &mut size)
    };
    (r == 0).then_some(data)
}

/// Grava (ou, com `None`, apaga) essa preferência. Devolve se deu certo.
pub fn set_ducking_preference(pref: Option<u32>) -> bool {
    use windows_sys::Win32::System::Registry::{RegDeleteKeyValueW, RegSetKeyValueW, HKEY_CURRENT_USER, REG_DWORD};
    let (key, value) = (wide(DUCK_KEY), wide(DUCK_VALUE));
    let r = unsafe {
        match pref {
            Some(v) => RegSetKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr(), REG_DWORD, &v as *const u32 as *const _, 4),
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), value.as_ptr()),
        }
    };
    r == 0
}

/// Traz a janela ao primeiro plano (ex.: link de convite aberto com o app em segundo plano).

pub fn focus(w: &slint::Window) {
    w.set_minimized(false);
    w.with_winit_window(|ww| ww.focus_window());
}

pub fn minimize(w: &slint::Window) {
    w.set_minimized(true);
}

/// Tira o estado maximizado na hora, antes da tela cheia: janela sem borda que continua
/// maximizada é cortada pelo winit na área sem a barra de tarefas. Vai direto no winit porque o
/// Slint, mudando as duas coisas juntas, aplica a tela cheia primeiro.
pub fn unmaximize_now(w: &slint::Window) {
    w.with_winit_window(|ww| ww.set_maximized(false));
}

pub fn toggle_maximize(w: &slint::Window) {
    w.set_maximized(!w.is_maximized());
}
