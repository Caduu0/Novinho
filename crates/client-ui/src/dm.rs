//! Mensagem direta no app: aba "DM's", lista de pessoas, bloqueio, fixado e a aba DM do painel.
//! A conversa usa o mesmo chat dos canais (`cur_channel` aponta para o canal escondido dela).
use std::{cmp::Reverse, collections::HashMap, thread};

use chrono::{Datelike, Local, TimeZone};
use novinho_proto::{DmDto, Id, Message};
use slint::ComponentHandle;

use super::*;

/// Quantas mensagens dos outros chegaram depois da última que li.
fn count_unread(msgs: &[Message], seen: Id, me: Id) -> usize {
    msgs.iter().filter(|m| m.id > seen && m.author.id != me).count()
}

/// Ordem da lista: fixado, mais recente primeiro, desativadas no fim.
fn sort_key(d: &DmDto) -> (bool, bool, Reverse<i64>) {
    (d.disabled, !d.pinned, Reverse(d.last_at.unwrap_or(0)))
}

/// Hora curta da lista: "20:31", "ontem", "seg" ou "03/11".
fn when<T: TimeZone>(at: chrono::DateTime<T>, now: chrono::DateTime<T>, clock: &str) -> String
where
    T::Offset: std::fmt::Display,
{
    match (now.date_naive() - at.date_naive()).num_days() {
        0 => at.format(clock).to_string(),
        1 => "ontem".into(),
        2..=6 => ["seg", "ter", "qua", "qui", "sex", "sáb", "dom"][at.weekday().num_days_from_monday() as usize].into(),
        _ => at.format("%d/%m").to_string(),
    }
}

fn short_time(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|t| when(t, Local::now(), style::clock_format())).unwrap_or_default()
}

impl Ctx {
    pub(crate) fn is_dm(&self, channel: Id) -> bool {
        channel != 0 && self.st.lock().unwrap().dm.items.iter().any(|d| d.channel_id == Some(channel))
    }

    pub(crate) fn can_dm(&self, user: Id) -> bool {
        self.st.lock().unwrap().dm.people.contains(&user)
    }

    /// Busca a lista no servidor (e conta as não lidas).
    pub(crate) fn reload_dms(&self) {
        let Some(api) = self.api() else { return };
        // servidor antigo não tem DM: fica sem a aba
        let home = api.dm_home().unwrap_or_default();
        let me = self.st.lock().unwrap().user.as_ref().map(|u| u.id).unwrap_or(0);
        let mut unread = HashMap::new();
        for d in &home.items {
            let (Some(channel), Some(last)) = (d.channel_id, d.last_message_id) else { continue };
            let seen = self.seen_of(channel);
            if last > seen {
                let n = api.messages(channel).map(|m| count_unread(&m, seen, me)).unwrap_or(0);
                unread.insert(d.user.id, n);
            }
        }
        let gone = {
            let mut s = self.st.lock().unwrap();
            s.dm = home;
            s.dm_unread = unread;
            // a conversa aberta deixou de existir para mim (sem permissão, conta desativada ou apagada)
            let gone = s.dm_view && s.cur_channel != 0 && !s.dm.items.iter().any(|d| d.channel_id == Some(s.cur_channel));
            if gone {
                s.cur_channel = 0;
                s.dm_with = 0;
                s.messages.clear();
            }
            gone
        };
        if gone {
            self.push_sidebar();
            self.push_messages();
        }
        let leave = {
            let s = self.st.lock().unwrap();
            s.dm_view && !s.perms.contains("direct_messages")
        };
        if leave {
            self.dm_show(false);
        }
        self.push_dms();
    }

    pub(crate) fn push_dms(&self) {
        let (home, unread, view, with, online, available, people) = {
            let s = self.st.lock().unwrap();
            let online: Vec<Id> = s.members.iter().filter(|m| m.online).map(|m| m.user.id).collect();
            let me = s.user.as_ref().map(|u| u.id).unwrap_or(0);
            // Lista do "+": contas ativas com o chat liberado (o servidor manda os ids em `people`).
            let mut people: Vec<(User, bool)> = s
                .members
                .iter()
                .filter(|m| !m.disabled && m.user.id != me && s.dm.people.contains(&m.user.id))
                .map(|m| (m.user.clone(), m.online))
                .collect();
            let total = people.len();
            let q = PEOPLE_Q.lock().unwrap().trim().to_lowercase();
            if !q.is_empty() {
                people.retain(|(u, _)| {
                    u.username.to_lowercase().contains(&q) || style::nick(&u.username, &u.display_name).to_lowercase().contains(&q)
                });
            }
            people.sort_by(|a, b| {
                b.1.cmp(&a.1).then_with(|| {
                    style::nick(&a.0.username, &a.0.display_name)
                        .to_lowercase()
                        .cmp(&style::nick(&b.0.username, &b.0.display_name).to_lowercase())
                })
            });
            (s.dm.clone(), s.dm_unread.clone(), s.dm_view, s.dm_with, online, s.perms.contains("direct_messages"), (people, total))
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let name_of = |d: &DmDto| style::nick(&d.user.username, &d.user.display_name);
            let items: Vec<DmItem> = home
                .items
                .iter()
                .map(|d| {
                    let (photo, has_photo) = extras::photo_of(d.user.id);
                    DmItem {
                        username: d.user.username.clone().into(),
                        name: name_of(d).into(),
                        initials: initials(&name_of(d)).into(),
                        tint: tint_of(d.user.id),
                        name_color: role_color_for(d.user.id, d.user.role),
                        photo,
                        has_photo,
                        online: !d.disabled && online.contains(&d.user.id),
                        pinned: d.pinned,
                        blocked: d.blocked_by_me,
                        disabled: d.disabled,
                        unread: unread.get(&d.user.id).copied().unwrap_or(0) as i32,
                        time: d.last_at.filter(|_| !d.disabled).map(short_time).unwrap_or_default().into(),
                        current: view && d.user.id == with,
                    }
                })
                .collect();
            let g = w.global::<Dm>();
            let current = home.items.iter().find(|d| view && d.user.id == with);
            g.set_available(available);
            g.set_tab_open(view);
            g.set_unread(unread.values().sum::<usize>() as i32);
            g.set_pinned_name(home.items.iter().find(|d| d.pinned).map(name_of).unwrap_or_default().into());
            g.set_current(current.map(|d| d.user.username.clone()).unwrap_or_default().into());
            g.set_current_name(current.map(name_of).unwrap_or_default().into());
            g.set_current_online(current.is_some_and(|d| online.contains(&d.user.id)));
            g.set_blocked_by_me(current.is_some_and(|d| d.blocked_by_me));
            g.set_blocked_me(current.is_some_and(|d| d.blocked_me));
            g.set_reset(current.is_some_and(|d| d.reset));
            g.set_items(model(items));
            let (people, total) = people;
            g.set_people_total(total as i32);
            let people: Vec<DmItem> = people
                .iter()
                .map(|(u, on)| {
                    let name = style::nick(&u.username, &u.display_name);
                    let (photo, has_photo) = extras::photo_of(u.id);
                    DmItem {
                        username: u.username.clone().into(),
                        initials: initials(&name).into(),
                        name: name.into(),
                        tint: tint_of(u.id),
                        name_color: role_color_for(u.id, u.role),
                        photo,
                        has_photo,
                        online: *on,
                        ..Default::default()
                    }
                })
                .collect();
            g.set_people(model(people));
        });
    }

    /// Chamada ao abrir um canal: acerta em qual aba estamos.
    pub(crate) fn dm_entered(&self, channel: Id) {
        {
            let mut s = self.st.lock().unwrap();
            let with = s.dm.items.iter().find(|d| d.channel_id == Some(channel)).map(|d| d.user.id);
            s.dm_view = with.is_some();
            s.dm_with = with.unwrap_or(0);
            match with {
                Some(id) => {
                    s.dm_unread.remove(&id);
                }
                None => s.server_channel = channel,
            }
        }
        self.push_dms();
    }

    /// Voltei ao app com a conversa aberta na frente: o selo de não lida dela sai.
    pub(crate) fn dm_seen(&self) {
        let seen = {
            let mut s = self.st.lock().unwrap();
            let with = s.dm_with;
            s.dm_view && s.dm_unread.remove(&with).is_some()
        };
        if seen {
            self.push_dms();
        }
    }

    /// Chegou mensagem numa conversa direta.
    pub(crate) fn dm_arrived(&self, channel: Id, message: Id, mine: bool) {
        let looking = {
            let mut s = self.st.lock().unwrap();
            let looking = s.cur_channel == channel && win::app_in_front();
            let Some(i) = s.dm.items.iter().position(|d| d.channel_id == Some(channel)) else { return };
            let (user, newer) = (s.dm.items[i].user.id, s.dm.items[i].last_message_id < Some(message));
            s.dm.items[i].last_message_id = s.dm.items[i].last_message_id.max(Some(message));
            s.dm.items[i].last_at = Some(chrono::Utc::now().timestamp_millis());
            if mine || looking {
                s.dm_unread.remove(&user);
            } else if newer {
                *s.dm_unread.entry(user).or_insert(0) += 1;
            }
            s.dm.items.sort_by_key(sort_key);
            looking
        };
        if mine || looking {
            self.mark_read(channel);
        }
        self.push_dms();
    }

    /// Troca entre a aba do servidor e a "DM's".
    pub(crate) fn dm_show(&self, on: bool) {
        let (first, back) = {
            let mut s = self.st.lock().unwrap();
            if s.dm_view == on {
                return;
            }
            s.dm_view = on;
            s.dm_with = 0;
            s.cur_channel = 0;
            s.messages.clear();
            let first = s.dm.items.iter().find(|d| !d.disabled && d.channel_id.is_some()).and_then(|d| d.channel_id);
            let text = |id: Id| s.channels.iter().any(|c| c.id == id && c.kind == ChannelKind::Text);
            let back = Some(s.server_channel).filter(|id| text(*id)).or_else(|| s.channels.iter().find(|c| c.kind == ChannelKind::Text).map(|c| c.id));
            (first, back)
        };
        if on {
            self.leave_call_view();
        }
        attach::clear_pending(self);
        let _ = self.ui.upgrade_in_event_loop(|w| {
            w.global::<MsgUi>().set_pins(model(Vec::<PinItem>::new()));
            w.global::<MsgUi>().set_replying_id("".into());
        });
        self.push_dms();
        self.push_sidebar();
        self.push_messages();
        if let Some(channel) = if on { first } else { back } {
            self.load_channel(channel);
        }
    }

    pub(crate) fn dm_open(&self, username: &str) {
        let Some(api) = self.api() else { return };
        match api.dm_open(username) {
            Ok(channel) => {
                self.leave_call_view();
                self.reload_dms();
                self.load_channel(channel);
            }
            Err(e) => self.toast(false, e),
        }
    }

    /// O servidor avisou que algo mudou: lista, bloqueio, reset.
    pub(crate) fn dm_changed(&self) {
        self.reload_dms();
        let open = {
            let s = self.st.lock().unwrap();
            (s.dm_view && s.cur_channel != 0).then_some(s.cur_channel)
        };
        if let Some(channel) = open {
            self.load_channel(channel);
            self.reload_pins();
        }
    }

    pub(crate) fn dm_block(&self, username: &str, on: bool) {
        let Some(api) = self.api() else { return };
        match api.dm_set(username, "block", on) {
            Ok(()) => self.dm_changed(),
            Err(e) => self.toast(false, e),
        }
    }

    /// Aba DM do cartão do membro: só quem está fixado ou bloqueado, nunca mensagens.
    pub(crate) fn member_dms_load(&self, member: &str) {
        let Some(api) = self.api() else { return };
        let access = match api.member_dm_access(member) {
            Ok(a) => a,
            Err(e) => return self.toast(false, e),
        };
        let rows = match api.member_dms(member) {
            Ok(r) => r,
            Err(e) => return self.toast(false, e),
        };
        let member = member.to_string();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            if w.global::<UserCard>().get_username().as_str() != member {
                return;
            }
            let items: Vec<DmAdminItem> = rows
                .into_iter()
                .map(|r| {
                    let (photo, has_photo) = extras::photo_of(r.user.id);
                    let status = if r.disabled {
                        "Conta desativada"
                    } else if r.blocked {
                        "Bloqueado por este membro"
                    } else if r.blocked_by_other {
                        "Bloqueou este membro"
                    } else if r.pinned {
                        "Fixado no topo"
                    } else {
                        "Normal"
                    };
                    DmAdminItem {
                        username: r.user.username.clone().into(),
                        name: r.user.display_name.clone().into(),
                        initials: initials(&r.user.display_name).into(),
                        tint: tint_of(r.user.id),
                        photo,
                        has_photo,
                        status: status.into(),
                        pinned: r.pinned,
                        blocked: r.blocked,
                        disabled: r.disabled,
                    }
                })
                .collect();
            let g = w.global::<Dm>();
            g.set_admin_rows(model(items));
            g.set_admin_mode(access.mode.into());
            g.set_admin_allowed(access.allowed);
            g.set_admin_locked(access.locked);
        });
    }
}

/// Busca da janela do "+" (Nova conversa).
static PEOPLE_Q: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let g = window.global::<Dm>();
    let c = ctx.clone();
    g.on_search_people(move |q| {
        *PEOPLE_Q.lock().unwrap() = q.to_string();
        c.push_dms();
    });
    let c = ctx.clone();
    g.on_show(move |on| {
        let c = c.clone();
        thread::spawn(move || c.dm_show(on));
    });
    let c = ctx.clone();
    g.on_open(move |username| {
        let (c, username) = (c.clone(), username.to_string());
        thread::spawn(move || c.dm_open(&username));
    });
    let c = ctx.clone();
    g.on_pin(move |username, on| {
        let (c, username) = (c.clone(), username.to_string());
        thread::spawn(move || {
            let Some(api) = c.api() else { return };
            match api.dm_set(&username, "pin", on) {
                Ok(()) => c.reload_dms(),
                Err(e) => c.toast(false, e),
            }
        });
    });
    let c = ctx.clone();
    g.on_unblock(move |username| {
        let (c, username) = (c.clone(), username.to_string());
        thread::spawn(move || c.dm_block(&username, false));
    });
    let c = ctx.clone();
    g.on_admin_load(move |member| {
        let (c, member) = (c.clone(), member.to_string());
        thread::spawn(move || c.member_dms_load(&member));
    });
    let c = ctx.clone();
    g.on_admin_access(move |member, mode| {
        let (c, member) = (c.clone(), member.to_string());
        thread::spawn(move || {
            let Some(api) = c.api() else { return };
            match api.set_member_dm_access(&member, mode as i16) {
                Ok(()) => c.member_dms_load(&member),
                Err(e) => {
                    c.toast(false, e);
                    // refaz a chave: ela não pode ficar mostrando o que o servidor recusou
                    let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Dm>().set_admin_mode(-1));
                    c.member_dms_load(&member);
                }
            }
        });
    });
    let c = ctx.clone();
    g.on_admin_set(move |member, other, what, on| {
        let (c, member, other, what) = (c.clone(), member.to_string(), other.to_string(), what.to_string());
        thread::spawn(move || {
            let Some(api) = c.api() else { return };
            match api.member_dm_set(&member, &other, &what, on) {
                Ok(()) => c.member_dms_load(&member),
                Err(e) => c.toast(false, e),
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::{FixedOffset, TimeZone};
    use novinho_proto::{Role, User};

    fn msg(id: Id, author: Id) -> Message {
        let author = User { id: author, username: String::new(), display_name: String::new(), role: Role::Member, avatar: None };
        Message { id, channel_id: 1, guild_id: 1, author, content: String::new(), created_at: 0, edited: false, attachment: None, attachments: Vec::new(), reply_to: None, reactions: Vec::new(), pinned: false }
    }

    #[test]
    fn unread_counts_only_new_ones_from_the_other_side() {
        let msgs = [msg(1, 9), msg(2, 9), msg(3, 7), msg(4, 9)];
        assert_eq!(count_unread(&msgs, 1, 7), 2);
        assert_eq!(count_unread(&msgs, 4, 7), 0);
    }

    #[test]
    fn list_time_is_short() {
        let tz = FixedOffset::east_opt(0).unwrap();
        let at = |d, h| tz.with_ymd_and_hms(2026, 12, d, h, 31, 0).unwrap();
        assert_eq!(when(at(8, 20), at(8, 23), "%H:%M"), "20:31");
        assert_eq!(when(at(7, 20), at(8, 1), "%H:%M"), "ontem");
        assert_eq!(when(at(4, 20), at(8, 1), "%H:%M"), "sex");
        assert_eq!(when(at(1, 20), at(8, 1), "%H:%M"), "01/12");
    }
}
