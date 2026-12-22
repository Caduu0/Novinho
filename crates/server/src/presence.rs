//! Presença online (contagem de conexões no gateway) e estado de voz, em memória.
//! Nada disso é persistido: reiniciar o servidor zera, e os clientes reconectam.
//! Quem sai da call e volta em até `MUTE_KEEP` continua na mesma "estadia": os mudos (o de moderador
//! aqui, e o "só para mim" em cada app) ficam como estavam. Passou disso, começa limpo.

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use novinho_proto::{Id, VoiceStatus};

/// Por quanto tempo fora da call os mudos continuam valendo.
pub const MUTE_KEEP: Duration = Duration::from_secs(5 * 60);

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
    /// user_id -> quando saiu da call (só quem está fora).
    left: HashMap<Id, Instant>,
    /// user_id -> início da estadia na call (ms; 0 = não dá para saber, o servidor acabou de ligar).
    stay: HashMap<Id, i64>,
    /// user_id -> o que o app da pessoa informou (mudo, sem microfone, a quem assiste).
    status: HashMap<Id, VoiceStatus>,
    /// user_id -> por onde está cada conexão aberta (vazio = app de PC).
    platform: HashMap<Id, Vec<String>>,
}

pub struct Presence {
    inner: Mutex<Inner>,
    /// Quando o servidor ligou.
    boot: Instant,
}

impl Default for Presence {
    fn default() -> Self {
        Self { inner: Default::default(), boot: Instant::now() }
    }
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
        self.set_voice_at(user_id, channel, Instant::now())
    }

    /// Igual a `set_voice`, dizendo quando a pessoa entrou ou saiu de verdade.
    pub fn set_voice_at(&self, user_id: Id, channel: Option<Id>, now: Instant) -> Option<Id> {
        let mut g = self.inner.lock().unwrap();
        match channel {
            Some(c) => {
                let old = g.voice.get(&user_id).copied();
                if old.is_none() {
                    let back = g.left.remove(&user_id).map(|t| now.saturating_duration_since(t));
                    // sem saída anotada logo depois de ligar: a pessoa podia já estar na call antes
                    let unknown = back.is_none() && now.saturating_duration_since(self.boot) <= MUTE_KEEP;
                    if !back.is_some_and(|d| d <= MUTE_KEEP) {
                        g.forced.remove(&user_id);
                        g.stay.insert(user_id, if unknown { 0 } else { crate::app::now_ms() });
                    }
                }
                let order = match old {
                    Some((same, order)) if same == c => order,
                    _ => {
                        g.joins += 1;
                        g.joins
                    }
                };
                g.voice.insert(user_id, (c, order));
                g.voice_at.insert(user_id, now);
                g.since.entry(user_id).or_insert(now);
                old.map(|(c, _)| c)
            }
            // o mudo de moderador fica por `MUTE_KEEP`: sair e voltar para a call não livra ninguém
            None => {
                g.voice_at.remove(&user_id);
                g.status.remove(&user_id);
                if let Some(t) = g.since.remove(&user_id) {
                    *g.finished.entry(user_id).or_insert(0) += t.elapsed().as_millis() as i64;
                }
                let old = g.voice.remove(&user_id).map(|(c, _)| c);
                if old.is_some() {
                    g.left.insert(user_id, now);
                }
                old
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

    /// Mute imposto por moderador (mic, fone). Para quem está fora da call, o que valeria se voltasse agora.
    pub fn forced_of(&self, user_id: Id) -> (bool, bool) {
        self.forced_at(user_id, Instant::now())
    }

    fn forced_at(&self, user_id: Id, now: Instant) -> (bool, bool) {
        let g = self.inner.lock().unwrap();
        if g.left.get(&user_id).is_some_and(|t| now.saturating_duration_since(*t) > MUTE_KEEP) {
            return (false, false);
        }
        g.forced.get(&user_id).copied().unwrap_or_default()
    }

    /// Início da estadia na call (ms). Só muda quando a pessoa volta depois de `MUTE_KEEP` fora.
    /// 0 = não dá para saber.
    pub fn stay_of(&self, user_id: Id) -> i64 {
        self.inner.lock().unwrap().stay.get(&user_id).copied().unwrap_or(0)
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

    /// Volta para a call `secs` segundos depois de sair, com um mudo de moderador no microfone.
    fn volta_depois_de(secs: u64) -> Presence {
        let p = Presence::default();
        let t0 = Instant::now();
        p.set_voice_at(1, Some(5), t0);
        p.force_mute(1, Some(true), None);
        p.set_voice_at(1, None, t0);
        p.set_voice_at(1, Some(6), t0 + Duration::from_secs(secs));
        p
    }

    #[test]
    fn mudo_de_moderador_vale_para_quem_volta_em_ate_5_minutos() {
        assert_eq!(volta_depois_de(1).forced_of(1), (true, false));
        assert_eq!(volta_depois_de(300).forced_of(1), (true, false));
    }

    #[test]
    fn mudo_de_moderador_acaba_para_quem_volta_depois_de_5_minutos() {
        assert_eq!(volta_depois_de(301).forced_of(1), (false, false));
    }

    #[test]
    fn quem_continua_na_call_nao_perde_o_mudo_com_o_tempo() {
        let p = Presence::default();
        let t0 = Instant::now();
        p.set_voice_at(1, Some(5), t0);
        p.force_mute(1, None, Some(true));
        // o aviso repetido e a troca de canal não contam como saída
        p.set_voice_at(1, Some(5), t0 + Duration::from_secs(3600));
        p.set_voice_at(1, Some(6), t0 + Duration::from_secs(7200));
        assert_eq!(p.forced_of(1), (false, true));
    }

    #[test]
    fn fora_da_call_o_mudo_so_vale_dentro_do_prazo() {
        let p = Presence::default();
        let t0 = Instant::now();
        p.set_voice_at(1, Some(5), t0);
        p.force_mute(1, Some(true), None);
        p.set_voice_at(1, None, t0);
        assert_eq!(p.forced_at(1, t0 + Duration::from_secs(300)), (true, false));
        assert_eq!(p.forced_at(1, t0 + Duration::from_secs(301)), (false, false));
    }

    #[test]
    fn a_estadia_na_call_so_recomeca_depois_de_5_minutos_fora() {
        let p = Presence::default();
        let t0 = Instant::now() + Duration::from_secs(1000); // servidor ligado há tempo
        p.set_voice_at(1, Some(5), t0);
        let first = p.stay_of(1);
        assert_ne!(first, 0);
        std::thread::sleep(Duration::from_millis(3));
        p.set_voice_at(1, None, t0);
        p.set_voice_at(1, Some(5), t0 + Duration::from_secs(300));
        assert_eq!(p.stay_of(1), first);
        p.set_voice_at(1, None, t0 + Duration::from_secs(400));
        p.set_voice_at(1, Some(5), t0 + Duration::from_secs(701));
        assert!(p.stay_of(1) > first);
    }

    #[test]
    fn logo_depois_de_reiniciar_o_servidor_nao_sabe_ha_quanto_tempo_a_pessoa_esta() {
        let p = Presence::default();
        p.set_voice_at(1, Some(5), Instant::now() + Duration::from_secs(8));
        assert_eq!(p.stay_of(1), 0);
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
