//! Ações rápidas nas mensagens: responder, reagir, fixar, copiar e a tecla Shift (lixeira).

use std::thread;

use novinho_proto::{Id, Message};
use slint::ComponentHandle;

use super::*;

/// Itens de reação de uma mensagem para a tela (`me_id` marca as que eu fiz).
pub fn reaction_items(m: &Message, me_id: Id) -> Vec<ReactionItem> {
    m.reactions
        .iter()
        .map(|g| ReactionItem { emoji: g.emoji.clone().into(), count: g.users.len() as i32, mine: g.users.contains(&me_id) })
        .collect()
}

/// Preenche a citação, a fixação e as reações no item da tela.
pub fn fill_item(item: &mut MessageItem, m: &Message, me_id: Id) {
    item.pinned = m.pinned;
    item.reactions = model(reaction_items(m, me_id));
    if let Some(r) = &m.reply_to {
        item.reply = true;
        item.reply_id = r.id.to_string().into();
        item.reply_missing = r.missing;
        item.reply_author = r.author_name.clone().into();
        item.reply_text = r.snippet.clone().into();
    }
}

/// Shift apertado agora? (só no Windows; nos outros sistemas, nunca)
fn shift_down() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
        (GetAsyncKeyState(VK_SHIFT as i32) as u16 & 0x8000) != 0
    }
    #[cfg(not(windows))]
    false
}

/// Junta quebras de linha e espaços repetidos: a faixa do topo mostra a fixada numa linha só.
fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Ctx {
    /// Atualiza as reações/fixação de uma mensagem que já está na tela.
    pub fn apply_meta(&self, channel_id: Id, message_id: Id, reactions: Vec<novinho_proto::ReactionGroup>, pinned: bool) {
        let changed = {
            let mut s = self.st.lock().unwrap();
            if channel_id != s.cur_channel {
                false
            } else {
                match s.messages.iter_mut().find(|x| x.id == message_id) {
                    Some(x) => {
                        x.reactions = reactions;
                        x.pinned = pinned;
                        true
                    }
                    None => false,
                }
            }
        };
        if changed {
            self.push_messages();
        }
        // a lista de fixadas, se estiver aberta, acompanha
        self.reload_pins();
    }

    pub fn reload_pins(&self) {
        let (api, channel) = {
            let s = self.st.lock().unwrap();
            (s.api.clone(), s.cur_channel)
        };
        let Some(api) = api else { return };
        if channel == 0 {
            return;
        }
        let ui = self.ui.clone();
        thread::spawn(move || {
            let Ok(list) = api.pins(channel) else { return };
            let _ = ui.upgrade_in_event_loop(move |w| {
                let items: Vec<PinItem> = list
                    .iter()
                    .map(|m| {
                        let (photo, has_photo) = extras::photo_of(m.author.id);
                        PinItem {
                            id: m.id.to_string().into(),
                            author: m.author.display_name.clone().into(),
                            username: m.author.username.clone().into(),
                            initials: initials(&m.author.display_name).into(),
                            tint: rgb(avatar_color(m.author.id)),
                            photo,
                            has_photo,
                            name_color: role_color_for(m.author.id, m.author.role),
                            time: hhmm(m.created_at).into(),
                            text: if m.content.is_empty() { "(anexo)".into() } else { m.content.clone().into() },
                            flat: if m.content.is_empty() { "(anexo)".into() } else { one_line(&m.content).into() },
                        }
                    })
                    .collect();
                let ui = w.global::<MsgUi>();
                // se a fixada que estava na faixa sumiu, volta para a mais recente
                if ui.get_pin_idx() as usize >= items.len() {
                    ui.set_pin_idx(0);
                }
                ui.set_pins(model(items));
            });
        });
    }
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    window.global::<Keys>().on_shift_down(shift_down);

    {
        let c = ctx.clone();
        window.on_send_reply(move |text, reply| {
            let text = text.trim().to_string();
            let Ok(reply_to) = reply.parse::<Id>() else { return };
            let channel = c.st.lock().unwrap().cur_channel;
            if channel == 0 || text.is_empty() {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.send_reply(channel, &text, Some(reply_to)) {
                    Ok(m) => c.on_event(Event::MessageCreate(m)),
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.global::<MsgUi>().on_react(move |mid, emoji| {
            let Ok(mid) = mid.parse::<Id>() else { return };
            let emoji = emoji.to_string();
            let channel = c.st.lock().unwrap().cur_channel;
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                if let Err(e) = api.react(channel, mid, &emoji) {
                    c.toast(false, e);
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.global::<MsgUi>().on_pin(move |mid, pin| {
            let Ok(mid) = mid.parse::<Id>() else { return };
            let channel = c.st.lock().unwrap().cur_channel;
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.set_pinned(channel, mid, pin) {
                    Ok(()) => c.toast(true, if pin { "Mensagem fixada." } else { "Mensagem desafixada." }),
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    window.global::<MsgUi>().on_copy(|text| {
        let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text.to_string()));
    });
    {
        let c = ctx.clone();
        window.global::<MsgUi>().on_load_pins(move || c.reload_pins());
    }
}

#[cfg(test)]
mod tests {
    use super::one_line;

    #[test]
    fn fixada_com_varias_linhas_vira_uma_linha_so() {
        let text = ["combinado:", "1) sábado", "", "  2) mapa "].join("\n");
        assert_eq!(one_line(&text), "combinado: 1) sábado 2) mapa");
    }
}
