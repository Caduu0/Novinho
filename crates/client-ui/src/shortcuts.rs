//! Atalhos de teclado dentro do app (valem com o Novinho na frente): busca rápida (Ctrl+K),
//! trocar de canal (Alt+setas), editar a última mensagem (↑), tela cheia (F11).
//! As teclas em si são tratadas em `main.slint` (`handle-key`); aqui ficam as ações que precisam
//! da lista de canais e de pessoas.
use std::{
    sync::atomic::{AtomicBool, Ordering},
    thread,
};

use slint::{
    winit_030::winit::{
        event::{ElementState, WindowEvent},
        platform::scancode::PhysicalKeyExtScancode,
    },
    ComponentHandle, Model,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState;

use super::*;

static WAS_MAXIMIZED: AtomicBool = AtomicBool::new(false);

const MAX_CHANNELS: usize = 6;
const MAX_PEOPLE: usize = 4;

/// Tecla R (posição física).
const SCAN_R: u32 = 0x13;

/// Ctrl+R pressionado agora. AltGr (que o Windows conta como Ctrl+Alt) e tecla segurada não valem.
pub(crate) fn is_restart(event: &WindowEvent) -> bool {
    let WindowEvent::KeyboardInput { event, is_synthetic: false, .. } = event else { return false };
    let down = |vk: i32| unsafe { GetKeyState(vk) } < 0;
    event.state == ElementState::Pressed
        && !event.repeat
        && event.physical_key.to_scancode() == Some(SCAN_R)
        && down(0x11)
        && !down(0x12)
        && !down(0x10)
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let sc = window.global::<Shortcuts>();

    // Ctrl+K: canais (texto e voz) e pessoas que combinam com o que foi digitado
    {
        let c = ctx.clone();
        let weak = window.as_weak();
        sc.on_search(move |query| {
            let Some(w) = weak.upgrade() else { return };
            let q = query.trim().to_lowercase();
            let mut items: Vec<QuickItem> = Vec::new();
            {
                let s = c.st.lock().unwrap();
                let mut channels: Vec<&Channel> = s.channels.iter().filter(|ch| q.is_empty() || ch.name.to_lowercase().contains(&q)).collect();
                // texto antes de voz, sem mudar a ordem de cada grupo
                channels.sort_by_key(|ch| ch.kind == ChannelKind::Voice);
                for ch in channels.into_iter().take(MAX_CHANNELS) {
                    let cat = ch
                        .category_id
                        .and_then(|id| s.categories.iter().find(|c| c.id == id))
                        .map(|c| c.name.clone())
                        .unwrap_or_default();
                    items.push(QuickItem {
                        kind: if ch.kind == ChannelKind::Voice { 1 } else { 0 },
                        id: ch.id.to_string().into(),
                        label: ch.name.clone().into(),
                        sub: cat.into(),
                        idx: -1,
                    });
                }
            }
            if !q.is_empty() {
                let mut people = 0;
                for (i, m) in w.get_members().iter().enumerate() {
                    if people >= MAX_PEOPLE {
                        break;
                    }
                    // linhas de título de grupo (DONO / ADMIN / MEMBROS) não são pessoas
                    if !m.header.is_empty() {
                        continue;
                    }
                    if m.name.to_lowercase().contains(&q) || m.username.to_lowercase().contains(&q) {
                        items.push(QuickItem {
                            kind: 2,
                            id: m.username.clone(),
                            label: m.name.clone(),
                            sub: format!("@{}", m.username).into(),
                            idx: i as i32,
                        });
                        people += 1;
                    }
                }
            }
            w.global::<Shortcuts>().set_results(slint::ModelRc::new(slint::VecModel::from(items)));
        });
    }

    // Alt+↑ / Alt+↓: canal de texto anterior / próximo, na ordem da lista (voz fica de fora: entraria na call sem querer)
    {
        let c = ctx.clone();
        sc.on_step_channel(move |dir| {
            let (order, cur) = {
                let s = c.st.lock().unwrap();
                let known: std::collections::HashSet<Id> = s.categories.iter().map(|c| c.id).collect();
                let in_group = |ch: &Channel, cat: Id| ch.category_id.filter(|id| known.contains(id)).unwrap_or(0) == cat;
                let mut groups: Vec<Id> = vec![0];
                groups.extend(s.categories.iter().map(|c| c.id));
                let order: Vec<Id> = groups
                    .into_iter()
                    .flat_map(|g| s.channels.iter().filter(move |ch| ch.kind != ChannelKind::Voice && in_group(ch, g)).map(|ch| ch.id).collect::<Vec<_>>())
                    .collect();
                (order, s.cur_channel)
            };
            if order.is_empty() {
                return;
            }
            let n = order.len() as i64;
            let next = match order.iter().position(|id| *id == cur) {
                Some(p) => order[(p as i64 + dir as i64).rem_euclid(n) as usize],
                None if dir < 0 => order[order.len() - 1],
                None => order[0],
            };
            if next == cur {
                return;
            }
            c.set_status("");
            c.leave_call_view();
            let c = c.clone();
            thread::spawn(move || c.load_channel(next));
        });
    }

    // ↑ com o campo vazio: edita a última mensagem minha que tenha texto
    {
        let weak = window.as_weak();
        sc.on_edit_last(move || {
            let Some(w) = weak.upgrade() else { return };
            let Some(m) = w.get_messages().iter().filter(|m| m.mine && !m.id.is_empty() && !m.text.is_empty()).last() else { return };
            w.set_editing_id(m.id.clone());
            w.set_compose_text(m.text.clone());
            w.global::<Compose>().invoke_text_changed("".into());
            w.global::<MsgUi>().set_replying_id("".into());
            let f = w.global::<Files>();
            f.set_focus_tick(f.get_focus_tick() + 1);
        });
    }

    // F11: tela cheia da janela inteira (a tela cheia da transmissão continua como era)
    {
        let weak = window.as_weak();
        sc.on_toggle_fullscreen(move || {
            let Some(w) = weak.upgrade() else { return };
            if w.global::<Share>().get_fullscreen() {
                desktop::set_fullscreen(&w, false);
                return;
            }
            let window = w.window();
            if window.is_fullscreen() {
                window.set_fullscreen(false);
                if WAS_MAXIMIZED.load(Ordering::SeqCst) {
                    window.set_maximized(true);
                }
            } else {
                let maximized = window.is_maximized();
                WAS_MAXIMIZED.store(maximized, Ordering::SeqCst);
                if maximized {
                    win::unmaximize_now(window);
                }
                window.set_fullscreen(true);
            }
        });
    }
}
