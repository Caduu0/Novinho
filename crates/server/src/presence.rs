//! Presença online (contagem de conexões no gateway) e estado de voz, em memória.
//! Nada disso é persistido: reiniciar o servidor zera, e os clientes reconectam.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::Instant;

use novinho_proto::{Id, VoiceStatus};

#[derive(Default)]
struct Inner {
    /// user_id -> nº de conexões abertas no gateway.
    conns: HashMap<Id, u32>,
    /// user_id -> (canal de voz atual, ordem de entrada nele).
    voice: HashMap<Id, (Id, u64)>,
    /// user_id -> último aviso de "estou nesta call" (o app e o site repetem a cada 8 s).
    voice_at: HashMap<Id, Instant>,
    /// Contador das entradas em call.
    joins: u64,
    /// user_id -> desde quando o tempo em chamada ainda não foi somado.
    since: HashMap<Id, Instant>,
    /// Tempo de chamadas já encerradas, à espera de ir para o banco (ms).
    finished: HashMap<Id, i64>,
    /// user_id -> (mic mutado por moderador, fone mutado por moderador).
    forced: HashMap<Id, (bool, bool)>,
    /// user_id -> o que o app da pessoa informou (mudo, sem microfone, a quem assiste).
    status: HashMap<Id, VoiceStatus>,
    /// user_id -> por onde está cada conexão aberta (vazio = app de PC).
    platform: HashMap<Id, Vec<String>>,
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

    /// Guarda por onde a nova conexão entrou. `true` se o que aparece para os outros mudou.
    pub fn set_platform(&self, user_id: Id, p: &str) -> bool {
        let mut g = self.inner.lock().unwrap();
        let list = g.platform.entry(user_id).or_default();
        let before = effective(list);
        list.push(p.to_string());
        effective(list) != before
    }

    /// Uma conexão fechou (a pessoa continua online por outra). Devolve o novo valor se mudou.
    pub fn drop_platform(&self, user_id: Id, p: &str) -> Option<String> {
        let mut g = self.inner.lock().unwrap();
        let list = g.platform.get_mut(&user_id)?;
        let before = effective(list);
        if let Some(i) = list.iter().position(|x| x == p) {
            list.remove(i);
        }
        let now = effective(list);
        if list.is_empty() {
            g.platform.remove(&user_id);
        }
        (now != before).then_some(now)
    }

    /// Por onde a pessoa está online (vazio = app de PC ou offline).
    pub fn platform_of(&self, user_id: Id) -> String {
        let g = self.inner.lock().unwrap();
        if g.conns.contains_key(&user_id) { g.platform.get(&user_id).map(|l| effective(l)).unwrap_or_default() } else { String::new() }
    }

    pub fn online_ids(&self) -> HashSet<Id> {
        self.inner.lock().unwrap().conns.keys().copied().collect()
    }

    /// Define (ou limpa, com `None`) o canal de voz; devolve o canal anterior.
    pub fn set_voice(&self, user_id: Id, channel: Option<Id>) -> Option<Id> {
        let mut g = self.inner.lock().unwrap();
        match channel {
            Some(c) => {
                let old = g.voice.get(&user_id).copied();
                let order = match old {
                    Some((same, order)) if same == c => order,
                    _ => {
                        g.joins += 1;
                        g.joins
                    }
                };
                g.voice.insert(user_id, (c, order));
                g.voice_at.insert(user_id, Instant::now());
                g.since.entry(user_id).or_insert_with(Instant::now);
                old.map(|(c, _)| c)
            }
            // o mudo de moderador fica: sair e voltar para a call não livra ninguém
            None => {
                g.voice_at.remove(&user_id);
                g.status.remove(&user_id);
                if let Some(t) = g.since.remove(&user_id) {
                    *g.finished.entry(user_id).or_insert(0) += t.elapsed().as_millis() as i64;
                }
                g.voice.remove(&user_id).map(|(c, _)| c)
            }
        }
    }

    /// Depois de `when`, alguma conexão aberta da pessoa repetiu que ela está na call?
    pub fn still_in_voice(&self, user_id: Id, when: Instant) -> bool {
        let g = self.inner.lock().unwrap();
        g.conns.contains_key(&user_id) && g.voice_at.get(&user_id).is_some_and(|t| *t > when)
    }

    /// Tempo em chamada ainda não gravado (ms), das encerradas e das que continuam.
    pub fn drain_call_time(&self) -> HashMap<Id, i64> {
        let mut g = self.inner.lock().unwrap();
        let mut out = std::mem::take(&mut g.finished);
        let now = Instant::now();
        for (user, since) in g.since.iter_mut() {
            *out.entry(*user).or_insert(0) += now.duration_since(*since).as_millis() as i64;
            *since = now;
        }
        out
    }

    /// Guarda o estado informado pelo app; `true` se mudou.
    pub fn set_status(&self, user_id: Id, mut status: VoiceStatus) -> bool {
        // veio do cliente: o nome não pode crescer sem limite
        status.watching = status.watching.chars().take(64).collect();
        if !matches!(status.platform.as_str(), "" | "mobile" | "pc" | "web") {
            status.platform = "web".into();
        }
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
        self.inner.lock().unwrap().voice.get(&user_id).map(|v| v.0)
    }

    /// Pares (canal, usuário) em voz dentro de `channel_ids`, na ordem em que entraram.
    pub fn voice_in(&self, channel_ids: &[Id]) -> Vec<(Id, Id)> {
        let g = self.inner.lock().unwrap();
        let mut list: Vec<(u64, Id, Id)> = g
            .voice
            .iter()
            .filter(|(_, (c, _))| channel_ids.contains(c))
            .map(|(u, (c, order))| (*order, *c, *u))
            .collect();
        list.sort_unstable();
        list.into_iter().map(|(_, c, u)| (c, u)).collect()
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
    fn recarregar_o_site_no_meio_da_call_nao_deixa_fantasma() {
        let p = Presence::default();
        p.connect(1);
        p.set_voice(1, Some(5));
        std::thread::sleep(std::time::Duration::from_millis(5));
        let closed = Instant::now();
        p.disconnect(1);
        p.connect(1);
        assert!(!p.still_in_voice(1, closed)); // voltou, mas sem dizer que está na call
        std::thread::sleep(std::time::Duration::from_millis(5));
        p.set_voice(1, Some(5));
        assert!(p.still_in_voice(1, closed)); // só a conexão caiu: o aviso chegou de novo
        p.disconnect(1);
        assert!(!p.still_in_voice(1, closed)); // saiu de vez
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
    fn voz_fica_na_ordem_de_entrada() {
        let p = Presence::default();
        p.set_voice(3, Some(5));
        p.set_voice(1, Some(5));
        p.set_voice(2, Some(5));
        p.set_voice(3, Some(5)); // repetir o mesmo canal não muda o lugar
        assert_eq!(p.voice_in(&[5]), vec![(5, 3), (5, 1), (5, 2)]);
        p.set_voice(3, None);
        p.set_voice(3, Some(5));
        assert_eq!(p.voice_in(&[5]), vec![(5, 1), (5, 2), (5, 3)]);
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

/// O que aparece para os outros: com o app de PC aberto, nada (o app ganha);
/// só no site, o aparelho da conexão mais recente.
fn effective(list: &[String]) -> String {
    if list.iter().any(|p| p.is_empty()) { String::new() } else { list.last().cloned().unwrap_or_default() }
}
