//! Janela sem borda: arrastar, redimensionar e botões, via winit.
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

/// Traz a janela ao primeiro plano (ex.: link de convite aberto com o app em segundo plano).
pub fn focus(w: &slint::Window) {
    w.set_minimized(false);
    w.with_winit_window(|ww| ww.focus_window());
}

pub fn minimize(w: &slint::Window) {
    w.set_minimized(true);
}

pub fn toggle_maximize(w: &slint::Window) {
    w.set_maximized(!w.is_maximized());
}
