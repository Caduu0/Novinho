//! Presença online (contagem de conexões no gateway) e estado de voz, em memória.
//! Nada disso é persistido: reiniciar o servidor zera, e os clientes reconectam.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use novinho_proto::{Id, VoiceStatus};

#[derive(Default)]
struct Inner {
    /// user_id -> nº de conexões abertas no gateway.
    conns: HashMap<Id, u32>,
    /// user_id -> canal de voz atual.
    voice: HashMap<Id, Id>,
    /// user_id -> (mic mutado por moderador, fone mutado por moderador).
    forced: HashMap<Id, (bool, bool)>,
    /// user_id -> o que o app da pessoa informou (mudo, sem microfone, a quem assiste).
    status: HashMap<Id, VoiceStatus>,
}

#[derive(Default)]
pub struct Presence {
    inner: Mutex<Inner>,
}

impl Presence {
    /// Registra uma conexão. `true` se o usuário acabou de ficar online.
    pub fn connect(&self, user_id: Id) -> bool {
        let mut g = self.inner.lock().unwrap();
        let n = g.conns.entry(user_id).or_insert(0);
        *n += 1;
        *n == 1
    }

    /// Remove uma conexão. `true` se o usuário acabou de ficar offline (última conexão).
    pub fn disconnect(&self, user_id: Id) -> bool {
        let mut g = self.inner.lock().unwrap();
        match g.conns.get_mut(&user_id) {
            Some(n) if *n > 1 => {
                *n -= 1;
                false
            }
            Some(_) => {
                g.conns.remove(&user_id);
                true
            }
            None => false,
        }
    }

    pub fn online_ids(&self) -> HashSet<Id> {
        self.inner.lock().unwrap().conns.keys().copied().collect()
    }

    /// Define (ou limpa, com `None`) o canal de voz; devolve o canal anterior.
    pub fn set_voice(&self, user_id: Id, channel: Option<Id>) -> Option<Id> {
        let mut g = self.inner.lock().unwrap();
        match channel {
            Some(c) => g.voice.insert(user_id, c),
            // o mudo de moderador fica: sair e voltar para a call não livra ninguém
            None => {
                g.status.remove(&user_id);
                g.voice.remove(&user_id)
            }
        }
    }

    /// Guarda o estado informado pelo app; `true` se mudou.
    pub fn set_status(&self, user_id: Id, mut status: VoiceStatus) -> bool {
        // veio do cliente: o nome não pode crescer sem limite
        status.watching = status.watching.chars().take(64).collect();
        let mut g = self.inner.lock().unwrap();
        let old = g.status.insert(user_id, status.clone()).unwrap_or_default();
        old != status
    }

    pub fn status_of(&self, user_id: Id) -> VoiceStatus {
        self.inner.lock().unwrap().status.get(&user_id).cloned().unwrap_or_default()
    }

    /// Mute imposto por moderador; devolve o estado novo (mic, fone).
    pub fn force_mute(&self, user_id: Id, mic: Option<bool>, deaf: Option<bool>) -> (bool, bool) {
        let mut g = self.inner.lock().unwrap();
        let e = g.forced.entry(user_id).or_default();
        if let Some(m) = mic {
            e.0 = m;
        }
        if let Some(d) = deaf {
            e.1 = d;
        }
        let r = *e;
        if r == (false, false) {
            g.forced.remove(&user_id);
        }
        r
    }

    /// Mute imposto por moderador (mic, fone).
    pub fn forced_of(&self, user_id: Id) -> (bool, bool) {
        self.inner.lock().unwrap().forced.get(&user_id).copied().unwrap_or_default()
    }

    #[allow(dead_code)] // usado nos testes; útil para o painel admin
    pub fn voice_of(&self, user_id: Id) -> Option<Id> {
        self.inner.lock().unwrap().voice.get(&user_id).copied()
    }

    /// Pares (canal, usuário) em voz dentro de `channel_ids`.
    pub fn voice_in(&self, channel_ids: &[Id]) -> Vec<(Id, Id)> {
        let g = self.inner.lock().unwrap();
        g.voice
            .iter()
            .filter(|(_, c)| channel_ids.contains(c))
            .map(|(u, c)| (*c, *u))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn online_until_last_connection_closes() {
        let p = Presence::default();
        assert!(p.connect(1)); // ficou online
        assert!(!p.connect(1)); // segunda conexão: já estava
        assert!(p.online_ids().contains(&1));
        assert!(!p.disconnect(1)); // ainda resta uma
        assert!(p.online_ids().contains(&1));
        assert!(p.disconnect(1)); // última: offline
        assert!(!p.online_ids().contains(&1));
        assert!(!p.disconnect(1)); // desconectar de novo não entra em pânico nem vira "offline" de novo
    }

    #[test]
    fn voice_tracks_previous_channel() {
        let p = Presence::default();
        assert_eq!(p.set_voice(1, Some(5)), None);
        assert_eq!(p.voice_of(1), Some(5));
        assert_eq!(p.set_voice(1, Some(6)), Some(5));
        assert_eq!(p.set_voice(1, None), Some(6));
        assert_eq!(p.voice_of(1), None);
    }

    #[test]
    fn self_status_is_kept_while_in_voice_and_cleared_on_leave() {
        let p = Presence::default();
        p.set_voice(1, Some(5));
        let s = VoiceStatus { self_mute: true, watching: "x".repeat(200), ..Default::default() };
        assert!(p.set_status(1, s.clone()));
        assert!(!p.set_status(1, s));
        assert_eq!(p.status_of(1).watching.len(), 64);
        p.set_voice(1, Some(6));
        assert!(p.status_of(1).self_mute);
        p.set_voice(1, None);
        assert_eq!(p.status_of(1), VoiceStatus::default());
    }

    #[test]
    fn moderator_mute_survives_leaving_and_rejoining() {
        let p = Presence::default();
        p.set_voice(1, Some(5));
        p.force_mute(1, Some(true), None);
        p.set_voice(1, None);
        p.set_voice(1, Some(5));
        assert_eq!(p.forced_of(1), (true, false));
        assert_eq!(p.force_mute(1, Some(false), None), (false, false));
    }

    #[test]
    fn voice_in_filters_by_channels() {

        let p = Presence::default();
        p.set_voice(1, Some(5));
        p.set_voice(2, Some(9));
        assert_eq!(p.voice_in(&[5]), vec![(5, 1)]);
        assert!(p.voice_in(&[7]).is_empty());
    }
}
