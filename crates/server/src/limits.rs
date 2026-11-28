//! Limites em memória (zeram quando o servidor reinicia): tentativas de login.

use std::{collections::HashMap, sync::Mutex};

const WINDOW_MS: i64 = 10 * 60 * 1000;
const MAX_FAILURES: usize = 10;
/// Muitos nomes inventados não podem encher a memória: passou disso, limpa o que venceu.
const MAX_KEYS: usize = 10_000;

/// Senhas erradas nos últimos 10 minutos. A contagem é por (nome digitado + IP de quem tentou), para que
/// um desconhecido digitando o nome de outra pessoa só trave a si mesmo, nunca o login dela. Há também um
/// teto por IP, somando todos os nomes, que segura quem testa muitos nomes da mesma máquina.
#[derive(Default)]
pub struct LoginGuard(Mutex<HashMap<String, Vec<i64>>>);

const MAX_FAILURES_PER_IP: usize = 30;

fn pair_key(name: &str, ip: &str) -> String {
    format!("n:{name}|{ip}")
}

fn ip_key(ip: &str) -> String {
    format!("ip:{ip}")
}

impl LoginGuard {
    fn count(map: &HashMap<String, Vec<i64>>, key: &str, now: i64) -> usize {
        map.get(key).map_or(0, |t| t.iter().filter(|x| now - **x < WINDOW_MS).count())
    }

    pub fn blocked(&self, name: &str, ip: &str, now: i64) -> bool {
        let map = self.0.lock().unwrap();
        Self::count(&map, &pair_key(name, ip), now) >= MAX_FAILURES
            || Self::count(&map, &ip_key(ip), now) >= MAX_FAILURES_PER_IP
    }

    /// Bloqueio por chave simples (ex.: senha da Lixeira): conta por chave, sem IP.
    pub fn key_blocked(&self, key: &str, now: i64) -> bool {
        Self::count(&self.0.lock().unwrap(), key, now) >= MAX_FAILURES
    }

    pub fn key_failed(&self, key: &str, now: i64) {
        let mut map = self.0.lock().unwrap();
        let t = map.entry(key.to_string()).or_default();
        t.retain(|x| now - *x < WINDOW_MS);
        t.push(now);
    }

    pub fn failed(&self, name: &str, ip: &str, now: i64) {
        let mut map = self.0.lock().unwrap();
        if map.len() >= MAX_KEYS {
            map.retain(|_, t| t.iter().any(|x| now - *x < WINDOW_MS));
        }
        for key in [pair_key(name, ip), ip_key(ip)] {
            let t = map.entry(key).or_default();
            t.retain(|x| now - *x < WINDOW_MS);
            t.push(now);
        }
    }

    /// Confere e já conta a tentativa de uma vez só: muitos pedidos ao mesmo tempo não passam
    /// todos antes de o primeiro erro ser contado. `false` = bloqueado. Acertou: `key_succeeded`.
    pub fn key_attempt(&self, key: &str, now: i64) -> bool {
        let mut map = self.0.lock().unwrap();
        if map.len() >= MAX_KEYS {
            map.retain(|_, t| t.iter().any(|x| now - *x < WINDOW_MS));
        }
        let t = map.entry(key.to_string()).or_default();
        t.retain(|x| now - *x < WINDOW_MS);
        if t.len() >= MAX_FAILURES {
            return false;
        }
        t.push(now);
        true
    }

    pub fn key_succeeded(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
    }


    /// Acertou a senha: zera só a contagem desse nome nesse IP.
    pub fn succeeded(&self, name: &str, ip: &str) {
        self.0.lock().unwrap().remove(&pair_key(name, ip));
    }
}

/// Avisos que podem se repetir em sequência (cargo, conta desativada/reativada): no máximo um de
/// cada por pessoa a cada 10 minutos, para ninguém encher a caixa de e-mail dos outros.
#[derive(Default)]
pub struct MailThrottle(Mutex<HashMap<(i64, String), i64>>);

impl MailThrottle {
    pub fn allow(&self, user: i64, subject: &str, now: i64) -> bool {
        let mut map = self.0.lock().unwrap();
        if map.len() >= MAX_KEYS {
            map.retain(|_, t| now - *t < WINDOW_MS);
        }
        let key = (user, subject.to_string());
        if map.get(&key).is_some_and(|t| now - *t < WINDOW_MS) {
            return false;
        }
        map.insert(key, now);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_notices_are_held_back() {
        let t = MailThrottle::default();
        assert!(t.allow(1, "cargo", 0));
        assert!(!t.allow(1, "cargo", 1000));
        assert!(t.allow(1, "conta desativada", 1000), "outro assunto passa");
        assert!(t.allow(2, "cargo", 1000), "outra pessoa passa");
        assert!(t.allow(1, "cargo", WINDOW_MS + 1));
    }


    #[test]
    fn ten_wrong_passwords_lock_only_that_name_from_that_ip() {
        let g = LoginGuard::default();
        for i in 0..9 {
            g.failed("lia", "1.1.1.1", i);
        }
        assert!(!g.blocked("lia", "1.1.1.1", 10));
        g.failed("lia", "1.1.1.1", 10);
        assert!(g.blocked("lia", "1.1.1.1", 11));
        assert!(!g.blocked("theo", "1.1.1.1", 11), "outra conta, mesmo IP, não é afetada");
        assert!(!g.blocked("lia", "2.2.2.2", 11), "a dona da conta, de outro IP, entra normalmente");
        assert!(!g.blocked("lia", "1.1.1.1", WINDOW_MS + 11), "passa depois da janela");
    }

    #[test]
    fn one_ip_trying_many_names_is_held_back() {
        let g = LoginGuard::default();
        for i in 0..30 {
            g.failed(&format!("conta{i}"), "9.9.9.9", i as i64);
        }
        assert!(g.blocked("outra", "9.9.9.9", 40), "teto por IP vale para qualquer nome");
        assert!(!g.blocked("outra", "8.8.8.8", 40));
    }

    #[test]
    fn attempts_are_counted_before_checking_the_code() {
        let g = LoginGuard::default();
        for i in 0..10 {
            assert!(g.key_attempt("mfa:1", i));
        }
        assert!(!g.key_attempt("mfa:1", 11));
        assert!(g.key_attempt("mfa:2", 11), "outra conta não é afetada");
        g.key_succeeded("mfa:1");
        assert!(g.key_attempt("mfa:1", 12));
    }

    #[test]
    fn right_password_clears_the_count() {
        let g = LoginGuard::default();
        for i in 0..9 {
            g.failed("lia", "1.1.1.1", i);
        }
        g.succeeded("lia", "1.1.1.1");
        g.failed("lia", "1.1.1.1", 20);
        assert!(!g.blocked("lia", "1.1.1.1", 21));
    }
}
