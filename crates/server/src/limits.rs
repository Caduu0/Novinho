//! Limites em memória (zeram quando o servidor reinicia): tentativas de login.

use std::{collections::HashMap, sync::Mutex};

const WINDOW_MS: i64 = 10 * 60 * 1000;
const MAX_FAILURES: usize = 10;
/// Muitos nomes inventados não podem encher a memória: passou disso, limpa o que venceu.
const MAX_KEYS: usize = 10_000;

/// Senhas erradas por nome digitado nos últimos 10 minutos.
#[derive(Default)]
pub struct LoginGuard(Mutex<HashMap<String, Vec<i64>>>);

impl LoginGuard {
    pub fn blocked(&self, key: &str, now: i64) -> bool {
        let map = self.0.lock().unwrap();
        map.get(key).is_some_and(|t| t.iter().filter(|x| now - **x < WINDOW_MS).count() >= MAX_FAILURES)
    }

    pub fn failed(&self, key: &str, now: i64) {
        let mut map = self.0.lock().unwrap();
        if map.len() >= MAX_KEYS {
            map.retain(|_, t| t.iter().any(|x| now - *x < WINDOW_MS));
        }
        let t = map.entry(key.to_string()).or_default();
        t.retain(|x| now - *x < WINDOW_MS);
        t.push(now);
    }

    /// Confere e já conta a tentativa de uma vez só: muitos pedidos ao mesmo tempo não passam
    /// todos antes de o primeiro erro ser contado. `false` = bloqueado. Acertou: `succeeded`.
    pub fn attempt(&self, key: &str, now: i64) -> bool {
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

    pub fn succeeded(&self, key: &str) {
        self.0.lock().unwrap().remove(key);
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
    fn ten_wrong_passwords_lock_the_name_for_a_while() {
        let g = LoginGuard::default();
        for i in 0..9 {
            g.failed("lia", i);
        }
        assert!(!g.blocked("lia", 10));
        g.failed("lia", 10);
        assert!(g.blocked("lia", 11));
        assert!(!g.blocked("theo", 11), "outra conta não é afetada");
        assert!(!g.blocked("lia", WINDOW_MS + 11), "passa depois da janela");
    }

    #[test]
    fn attempts_are_counted_before_checking_the_code() {
        let g = LoginGuard::default();
        for i in 0..10 {
            assert!(g.attempt("mfa:1", i));
        }
        assert!(!g.attempt("mfa:1", 11));
        assert!(g.attempt("mfa:2", 11), "outra conta não é afetada");
        g.succeeded("mfa:1");
        assert!(g.attempt("mfa:1", 12));
    }

    #[test]
    fn right_password_clears_the_count() {
        let g = LoginGuard::default();
        for i in 0..9 {
            g.failed("lia", i);
        }
        g.succeeded("lia");
        g.failed("lia", 20);
        assert!(!g.blocked("lia", 21));
    }
}
