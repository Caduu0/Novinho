//! Ações rápidas nas mensagens: responder, reagir, fixar, copiar e a tecla Shift (lixeira).

use std::{sync::Mutex, thread};

use novinho_proto::{Attachment, Id, Message};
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
        item.reply_edited = r.edited;
        item.reply_author = crate::style::nick_by_name(&r.author_name).into();
        item.reply_text = crate::richtext::strip(&r.snippet).into();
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
        let c = self.clone();
        thread::spawn(move || {
            let Ok(list) = api.pins(channel) else { return };
            // fotos das fixadas entram na mesma fila de miniaturas do chat (por último = baixadas primeiro)
            let mut wanted = {
                let s = c.st.lock().unwrap();
                // trocou de canal enquanto a resposta vinha: descarta
                if s.cur_channel != channel {
                    return;
                }
                s.messages.clone()
            };
            wanted.extend(list.iter().cloned());
            *PINS.lock().unwrap() = list;
            c.want_attachments(&wanted);
            c.push_pins();
        });
    }

    /// Redesenha a faixa e a janela de fixadas com o que já chegou (inclusive miniaturas).
    pub fn push_pins(&self) {
        let st = self.st.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let channel = st.lock().unwrap().cur_channel;
            let list = pinned_messages();
            if list.iter().any(|m| m.channel_id != channel) {
                return;
            }
            let items: Vec<PinItem> = list.iter().map(pin_item).collect();
            let ui = w.global::<MsgUi>();
            // se a fixada que estava na faixa sumiu, volta para a mais recente
            if ui.get_pin_idx() as usize >= items.len() {
                ui.set_pin_idx(0);
            }
            ui.set_pins(model(items));
        });
    }
}

/// As fixadas como o servidor mandou por último.
static PINS: Mutex<Vec<Message>> = Mutex::new(Vec::new());

pub fn pinned_messages() -> Vec<Message> {
    PINS.lock().unwrap().clone()
}

/// Uma fixada pronta para a tela. Só na thread da interface.
fn pin_item(m: &Message) -> PinItem {
    let (photo, has_photo) = extras::photo_of(m.author.id);
    let atts = m.all_attachments();
    let (photos, files) = attach::rows(&atts);
    PinItem {
        id: m.id.to_string().into(),
        author: crate::style::nick(&m.author.username, &m.author.display_name).into(),
        username: m.author.username.clone().into(),
        initials: initials(&crate::style::nick(&m.author.username, &m.author.display_name)).into(),
        tint: tint_of(m.author.id),
        photo,
        has_photo,
        name_color: role_color_for(m.author.id, m.author.role),
        time: hhmm(m.created_at).into(),
        // sem texto e sem anexo na resposta = servidor antigo, que não manda os anexos das fixadas
        text: if m.content.is_empty() && atts.is_empty() { "(anexo)".into() } else { m.content.clone().into() },
        flat: banner_line(&m.content, &atts).into(),
        // sem texto, a linha de baixo já diz o que é: não repete ao lado do nome
        clip: if m.content.trim().is_empty() { Default::default() } else { attach_label(&atts).into() },
        photos: model(photos),
        files: model(files),
        fmt: crate::richtext::has_format(&m.content),
        styled: if crate::richtext::has_format(&m.content) { crate::richtext::styled(&crate::richtext::parse(&m.content)) } else { Default::default() },
    }
}

/// "1 foto", "2 arquivos", "3 anexos"; vazio sem anexo.
fn attach_label(atts: &[Attachment]) -> String {
    let (n, photos) = (atts.len(), atts.iter().filter(|a| a.image).count());
    match n {
        0 => String::new(),
        _ if photos == n => attach::plural(n, "foto", "fotos"),
        _ if photos == 0 => attach::plural(n, "arquivo", "arquivos"),
        _ => attach::plural(n, "anexo", "anexos"),
    }
}

/// A linha da faixa: o texto; sem texto, o nome do arquivo único ou o que há de anexo.
fn banner_line(content: &str, atts: &[Attachment]) -> String {
    let text = one_line(&crate::richtext::strip(content));
    if !text.is_empty() {
        return text;
    }
    match atts {
        [] => "(anexo)".into(),
        [a] if !a.image && !a.name.is_empty() => a.name.clone(),
        _ => attach_label(atts),
    }
}

/// Quantas páginas de 100 mensagens eu volto atrás da original antes de desistir.
const JUMP_PAGES: usize = 30;

impl Ctx {
    /// Vai até uma mensagem do canal aberto: se ela for antiga, baixa o histórico até ela.
    pub fn jump_to(&self, target: Id) {
        let (api, channel, mut list) = {
            let s = self.st.lock().unwrap();
            (s.api.clone(), s.cur_channel, s.messages.clone())
        };
        let Some(api) = api else { return };
        let c = self.clone();
        thread::spawn(move || {
            let loaded = list.iter().any(|m| m.id == target);
            if !loaded {
                for _ in 0..JUMP_PAGES {
                    let Some(oldest) = list.first().map(|m| m.id) else { break };
                    if oldest <= target {
                        break;
                    }
                    let Ok(mut page) = api.messages_before(channel, oldest) else { break };
                    if page.is_empty() {
                        break;
                    }
                    page.append(&mut list);
                    list = page;
                }
                if !list.iter().any(|m| m.id == target) {
                    c.toast(false, "Não encontrei essa mensagem.".to_string());
                    return;
                }
                {
                    let mut s = c.st.lock().unwrap();
                    if s.cur_channel != channel {
                        return;
                    }
                    // o que chegou enquanto eu buscava continua na tela
                    let last = list.last().map(|m| m.id).unwrap_or(0);
                    list.extend(s.messages.iter().filter(|m| m.id > last).cloned());
                    s.messages = list;
                }
                c.push_messages();
            }
            let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<MsgUi>().set_jump_id(target.to_string().into()));
        });
    }
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    {
        let c = ctx.clone();
        window.global::<MsgUi>().on_jump(move |mid| {
            if let Ok(mid) = mid.parse::<Id>() {
                c.jump_to(mid);
            }
        });
    }
    {
        // clique numa @menção: abre o mesmo cartão do clique no nome do autor
        let weak = window.as_weak();
        window.on_open_mention(move |label, x, y| {
            use slint::Model;
            let Some(w) = weak.upgrade() else { return };
            let name = label.trim_start_matches('@');
            // linhas de título de grupo (DONO / ADMIN / MEMBROS) não são pessoas
            let found = w.get_members().iter().position(|m| m.header.is_empty() && m.username.eq_ignore_ascii_case(name));
            if let Some(i) = found {
                w.invoke_open_member(i as i32, x, y);
            }
        });
    }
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
    use super::{attach_label, banner_line, one_line};
    use novinho_proto::Attachment;

    fn att(name: &str, image: bool) -> Attachment {
        Attachment { id: 1, name: name.into(), mime: String::new(), size: 1, image, removed: false }
    }

    #[test]
    fn fixada_com_anexo_diz_o_que_tem() {
        let (foto, pdf) = (att("a.png", true), att("regras.pdf", false));
        assert_eq!(attach_label(&[]), "");
        assert_eq!(banner_line("", &[]), "(anexo)");
        assert_eq!(attach_label(std::slice::from_ref(&foto)), "1 foto");
        assert_eq!(attach_label(&[pdf.clone(), pdf.clone()]), "2 arquivos");
        assert_eq!(attach_label(&[foto.clone(), pdf.clone()]), "2 anexos");
        assert_eq!(banner_line("", &[foto]), "1 foto");
        assert_eq!(banner_line("", std::slice::from_ref(&pdf)), "regras.pdf");
        assert_eq!(banner_line("leiam   isso", std::slice::from_ref(&pdf)), "leiam isso");
        // a faixa mostra o texto limpo, sem os símbolos de negrito, itálico e sublinhado
        assert_eq!(banner_line("**leiam** __isso__", &[pdf]), "leiam isso");
    }

    #[test]
    fn fixada_com_varias_linhas_vira_uma_linha_so() {
        let text = ["combinado:", "1) sábado", "", "  2) mapa "].join("\n");
        assert_eq!(one_line(&text), "combinado: 1) sábado 2) mapa");
    }
}
