//! Canais não lidos: guarda neste computador até onde cada conta leu cada canal de texto.

use std::collections::HashMap;

use novinho_client_core::prefs::save_prefs;
use novinho_proto::{Channel, ChannelKind, Id};

use super::Ctx;

fn key(user: Id, channel: Id) -> String {
    format!("{user}:{channel}")
}

/// Há mensagem depois do que esta conta já leu? Canal nunca visto não conta (ver `baseline`).
pub fn is_unread(read: &HashMap<String, Id>, user: Id, c: &Channel) -> bool {
    let (Some(last), Some(seen)) = (c.last_message_id, read.get(&key(user, c.id))) else { return false };
    c.kind == ChannelKind::Text && last > *seen
}

/// Canal que aparece pela primeira vez conta como lido até aqui (nada de tudo piscando na estreia).
pub fn baseline(read: &mut HashMap<String, Id>, user: Id, channels: &[Channel]) -> bool {
    let mut changed = false;
    for c in channels.iter().filter(|c| c.kind == ChannelKind::Text) {
        read.entry(key(user, c.id)).or_insert_with(|| {
            changed = true;
            c.last_message_id.unwrap_or(0)
        });
    }
    changed
}

impl Ctx {
    fn me_id(&self) -> Id {
        self.st.lock().unwrap().user.as_ref().map(|u| u.id).unwrap_or(0)
    }

    /// Até onde esta conta já leu o canal (0 = nada).
    pub(crate) fn seen_of(&self, channel: Id) -> Id {
        let me = self.me_id();
        self.prefs.lock().unwrap().last_read.get(&key(me, channel)).copied().unwrap_or(0)
    }

    /// Depois de carregar a lista de canais.
    pub(crate) fn baseline_reads(&self) {
        let (me, channels) = (self.me_id(), self.st.lock().unwrap().channels.clone());
        let mut p = self.prefs.lock().unwrap();
        if baseline(&mut p.last_read, me, &channels) {
            save_prefs(&p);
        }
    }

    /// Marca o canal como lido até a última mensagem conhecida. `true` se havia algo novo.
    pub(crate) fn mark_read(&self, channel: Id) -> bool {
        let me = self.me_id();
        let last = {
            let s = self.st.lock().unwrap();
            let in_list = s.channels.iter().find(|c| c.id == channel).and_then(|c| c.last_message_id);
            let loaded = (s.cur_channel == channel).then(|| s.messages.last().map(|m| m.id)).flatten();
            in_list.max(loaded)
        };
        let Some(last) = last else { return false };
        let mut p = self.prefs.lock().unwrap();
        let old = p.last_read.insert(key(me, channel), last);
        if old == Some(last) {
            return false;
        }
        save_prefs(&p);
        true
    }

    /// Chegou mensagem: guarda como a última do canal; se é minha ou estou olhando, já fica lida.
    pub(crate) fn message_arrived(&self, channel: Id, message: Id, mine: bool) {
        let me = self.me_id();
        let looking = {
            let mut s = self.st.lock().unwrap();
            let looking = s.cur_channel == channel && super::win::app_in_front();
            let Some(c) = s.channels.iter_mut().find(|c| c.id == channel) else { return };
            c.last_message_id = c.last_message_id.max(Some(message));
            looking
        };
        {
            // canal sem registro: o que veio antes desta mensagem conta como lido
            let mut p = self.prefs.lock().unwrap();
            p.last_read.entry(key(me, channel)).or_insert(message - 1);
        }
        if mine || looking {
            self.mark_read(channel);
        }
        self.push_channels();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn channel(id: Id, last: Option<Id>) -> Channel {
        Channel { id, guild_id: 1, name: "geral".into(), kind: ChannelKind::Text, category_id: None, position: 0, restricted: false, last_message_id: last }
    }

    #[test]
    fn first_sight_is_read_and_new_messages_are_not() {
        let mut read = HashMap::new();
        assert!(!is_unread(&read, 7, &channel(2, Some(100))));
        assert!(baseline(&mut read, 7, &[channel(2, Some(100)), channel(3, None)]));
        assert!(!is_unread(&read, 7, &channel(2, Some(100))));
        assert!(is_unread(&read, 7, &channel(2, Some(101))));
        assert!(is_unread(&read, 7, &channel(3, Some(5))));
        // outra conta no mesmo computador tem a própria leitura
        assert!(!is_unread(&read, 8, &channel(2, Some(101))));
    }
}
