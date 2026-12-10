//! O campo de mensagem de verdade, desenhado sem tela: Shift+Enter quebra a linha, Enter envia.
use std::{cell::RefCell, rc::Rc};

use slint::platform::software_renderer::{MinimalSoftwareWindow, RepaintBufferType};
use slint::platform::{Key, Platform, WindowAdapter, WindowEvent};
use slint::{ComponentHandle, SharedString};

use super::*;

struct Headless(Rc<MinimalSoftwareWindow>);

impl Platform for Headless {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

#[test]
fn shift_enter_quebra_a_linha_e_enter_envia() {
    let screen = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    slint::platform::set_platform(Box::new(Headless(screen.clone()))).unwrap();
    let w = MainWindow::new().unwrap();
    richedit::wire(&w);
    w.window().show().unwrap();
    screen.set_size(slint::PhysicalSize::new(1200, 800));
    w.set_logged_in(true);
    w.set_current_guild("1".into());
    w.set_current_channel("2".into());

    let sent: Rc<RefCell<Vec<String>>> = Default::default();
    let s = sent.clone();
    w.on_send_message(move |t| s.borrow_mut().push(t.to_string()));

    let mut pixels = vec![slint::Rgb8Pixel::default(); 1200 * 800];
    let mut draw = || {
        slint::platform::update_timers_and_animations();
        screen.request_redraw();
        screen.draw_if_needed(|r| {
            r.render(&mut pixels, 1200);
        });
    };
    draw();
    let files = w.global::<Files>();
    files.set_focus_tick(files.get_focus_tick() + 1);
    draw();

    let press = |text: SharedString| {
        w.window().dispatch_event(WindowEvent::KeyPressed { text: text.clone() });
        w.window().dispatch_event(WindowEvent::KeyReleased { text });
    };
    let shift_enter = || {
        w.window().dispatch_event(WindowEvent::KeyPressed { text: Key::Shift.into() });
        press(Key::Return.into());
        w.window().dispatch_event(WindowEvent::KeyReleased { text: Key::Shift.into() });
    };

    press("a".into());
    shift_enter();
    press("b".into());
    shift_enter();
    shift_enter();
    press("c".into());
    draw();
    assert_eq!(w.get_compose_text().as_str(), "a\nb\n\nc");
    assert!(sent.borrow().is_empty(), "Shift+Enter não envia");

    press(Key::Return.into());
    draw();
    assert_eq!(*sent.borrow(), vec!["a\nb\n\nc".to_string()]);
    assert_eq!(w.get_compose_text().as_str(), "", "a caixa limpa depois de enviar");

    // texto gigante: a caixa para de crescer e continua aceitando
    for i in 0..60 {
        press(format!("{}", i % 10).into());
        shift_enter();
    }
    press("z".into());
    draw();
    press(Key::Return.into());
    draw();
    assert_eq!(sent.borrow()[1].lines().count(), 61);
}
