//! Overlay da call: janela sempre por cima, que o mouse atravessa, com a cor #010203 transparente.
use std::{sync::Mutex, time::Duration};

use slint::{
    winit_030::{
        winit::{
            dpi::PhysicalPosition,
            platform::windows::WindowExtWindows,
            raw_window_handle::{HasWindowHandle, RawWindowHandle},
        },
        WinitWindowAccessor,
    },
    ComponentHandle, Timer, TimerMode, Weak,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE,
    HWND_TOPMOST, LWA_ALPHA, LWA_COLORKEY, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_LAYERED,
    WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

use crate::OverlayWindow;

static OVERLAY: Mutex<Option<Weak<OverlayWindow>>> = Mutex::new(None);

/// Cria a janela (escondida) e guarda uma referência para o resto do app atualizar.
pub fn init() {
    if let Ok(o) = OverlayWindow::new() {
        *OVERLAY.lock().unwrap() = Some(o.as_weak());
        // A instância precisa viver até o fim do programa.
        std::mem::forget(o);
    }
}

/// Jogos (Valorant etc.) retomam o topo da pilha de janelas: reafirma "sempre por cima" de tempos em tempos.
pub fn keep_on_top() {
    let t = Box::leak(Box::new(Timer::default()));
    t.start(TimerMode::Repeated, Duration::from_millis(1000), || {
        let Some(o) = handle().and_then(|o| o.upgrade()) else { return };
        if !o.window().is_visible() {
            return;
        }
        o.window().with_winit_window(|ww| {
            if let Ok(h) = ww.window_handle() {
                if let RawWindowHandle::Win32(w) = h.as_raw() {
                    unsafe {
                        SetWindowPos(w.hwnd.get() as *mut core::ffi::c_void, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                    }
                }
            }
        });
    });
}

pub fn handle() -> Option<Weak<OverlayWindow>> {
    OVERLAY.lock().unwrap().clone()
}

fn style(o: &OverlayWindow, opacity: u8) {
    o.window().with_winit_window(|ww| {
        // Sem botão na barra de tarefas nem miniatura (só aparece o Novinho de verdade).
        ww.set_skip_taskbar(true);
        if let Ok(h) = ww.window_handle() {
            if let RawWindowHandle::Win32(w) = h.as_raw() {
                let hwnd = w.hwnd.get() as *mut core::ffi::c_void;
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(
                        hwnd,
                        GWL_EXSTYLE,
                        ex | (WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize,
                    );
                    // COLORREF é 0x00BBGGRR: #010203 => 0x00030201
                    // cor-chave some de vez; o resto fica com a opacidade escolhida
                    let alpha = (opacity.min(100) as u32 * 255 / 100) as u8;
                    SetLayeredWindowAttributes(hwnd, 0x0003_0201, alpha, LWA_COLORKEY | LWA_ALPHA);
                    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    });
}

fn place(o: &OverlayWindow, corner: u8) {
    o.window().with_winit_window(|ww| {
        let Some(m) = ww.current_monitor().or_else(|| ww.primary_monitor()) else { return };
        let (ms, mp, sz) = (m.size(), m.position(), ww.outer_size());
        let margin = (16.0 * ww.scale_factor()) as i32;
        let x = if corner % 2 == 0 { margin } else { ms.width as i32 - sz.width as i32 - margin };
        let y = if corner < 2 { margin } else { ms.height as i32 - sz.height as i32 - margin };
        ww.set_outer_position(PhysicalPosition::new(mp.x + x, mp.y + y));
    });
}

/// Mostra (se `visible`) ou esconde o overlay e o põe no canto escolhido.
pub fn apply(o: &OverlayWindow, visible: bool, corner: u8, opacity: u8) {
    if !visible {
        let _ = o.hide();
        return;
    }
    if o.window().is_visible() {
        // Já aberto: só reacomoda (o tamanho muda conforme entra/sai gente) e reaplica a opacidade.
        style(o, opacity);
        place(o, corner);
        return;
    }
    if o.show().is_err() {
        return;
    }
    style(o, opacity);
    place(o, corner);
    // O tamanho só fecha depois do layout: reposiciona logo em seguida.
    let w = o.as_weak();
    let t = Timer::default();
    t.start(TimerMode::SingleShot, Duration::from_millis(150), move || {
        if let Some(o) = w.upgrade() {
            place(&o, corner);
        }
    });
    std::mem::forget(t);
}
