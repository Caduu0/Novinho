//! Lista de convites do painel: ativos e encerrados, com filtro e busca. Também os textos da aba
//! Atividade (quanto tempo faz, tempo em chamada).

use std::sync::Mutex;

use novinho_proto::{AdminInvite, InviteUse};
use slint::{ComponentHandle, SharedString};

use super::admin_ui::{expires_in, format_date};
use super::*;

/// As duas listas como o servidor mandou por último: (ativos, encerrados).
static LISTS: Mutex<(Vec<AdminInvite>, Vec<AdminInvite>)> = Mutex::new((Vec::new(), Vec::new()));

pub fn store(active: Vec<AdminInvite>, closed: Vec<AdminInvite>) {
    *LISTS.lock().unwrap() = (active, closed);
}

/// Situação de um convite encerrado: (texto, cor, grupo do filtro).
/// Cor: 0 cinza, 1 verde, 2 vermelho, 3 amarelo. Grupo: 1 usados, 2 apagados, 3 venceram.
fn status(i: &AdminInvite) -> (String, i32, i32) {
    let max = i.max_uses.max(i.uses_left);
    let used = max - i.uses_left;
    if i.revoked_at.is_some() {
        (format!("Apagado {used}/{max}"), 2, 2)
    } else if i.uses_left == 0 {
        if max <= 1 { ("Usado 1/1".into(), 1, 1) } else { (format!("Esgotado {used}/{max}"), 3, 1) }
    } else {
        (format!("Venceu {used}/{max}"), 0, 3)
    }
}

fn kind(i: &AdminInvite) -> String {
    match (&i.email, i.account_hours) {
        (_, Some(h)) => format!("Temporário · conta {h}h"),
        (Some(_), None) => "Único".into(),
        (None, None) => "Universal".into(),
    }
}

fn validity(i: &AdminInvite) -> String {
    match i.expires_at {
        None => "nunca expira".into(),
        Some(t) => match ((t - i.created_at) as f64 / 86_400_000.0).round() as i64 {
            n if n <= 1 => "valia 1 dia".into(),
            n => format!("valia {n} dias"),
        },
    }
}

/// Quando deixou de valer: apagado, último uso (se esgotou) ou vencimento.
fn closed_at(i: &AdminInvite) -> Option<i64> {
    i.revoked_at.or_else(|| if i.uses_left == 0 { i.used_by.last().map(|u| u.at) } else { i.expires_at })
}

fn short(ms: i64) -> String {
    format_date(ms, "%d/%m %H:%M")
}

fn row(i: &AdminInvite, closed: bool, now: i64) -> AdminInviteRow {
    let max = i.max_uses.max(i.uses_left);
    let (status, tone, _) = if closed { status(i) } else { (format!("Ativo {}/{max}", max - i.uses_left), 1, 0) };
    let names: Vec<&str> = i.used_by.iter().map(|u| u.name.as_str()).collect();
    let used = |u: &InviteUse| SharedString::from(format!("{}  ·  {}", u.name, short(u.at)));
    let until = if closed {
        validity(i)
    } else {
        i.expires_at.map(|t| format!("vence {}", expires_in(t - now))).unwrap_or_else(|| "nunca expira".into())
    };
    AdminInviteRow {
        code: i.code.clone().into(),
        kind: kind(i).into(),
        email: i.email.clone().unwrap_or_default().into(),
        by: i.created_by_name.clone().into(),
        when: format!("{} · {until}", short(i.created_at)).into(),
        status: status.into(),
        tone,
        used: names.join(", ").into(),
        used_list: model(i.used_by.iter().map(used).collect::<Vec<_>>()),
        used_users: model(i.used_by.iter().map(|u| SharedString::from(u.username.as_str())).collect::<Vec<_>>()),
        by_user: i.created_by_username.clone().unwrap_or_default().into(),
        revoked_user: i.revoked_by.clone().unwrap_or_default().into(),
        revoked_by: i.revoked_by.clone().unwrap_or_default().into(),
        revoked_when: i.revoked_at.map(short).unwrap_or_default().into(),
        closed: closed_at(i).map(short).unwrap_or_else(|| "—".into()).into(),
    }
}

/// `filter`: 0 todos, 1 usados, 2 apagados, 3 venceram.
fn matches(i: &AdminInvite, filter: i32, search: &str) -> bool {
    if filter != 0 && status(i).2 != filter {
        return false;
    }
    let search = search.trim().to_lowercase();
    search.is_empty()
        || [i.code.as_str(), i.email.as_deref().unwrap_or(""), i.created_by_name.as_str(), i.revoked_by.as_deref().unwrap_or("")]
            .into_iter()
            .chain(i.used_by.iter().flat_map(|u| [u.name.as_str(), u.username.as_str()]))
            .any(|t| t.to_lowercase().contains(&search))
}

/// Mostra a subaba escolhida. Só na thread da interface.
pub fn show(w: &MainWindow) {
    let a = w.global::<Admin>();
    let lists = LISTS.lock().unwrap();
    let now = chrono::Local::now().timestamp_millis();
    let rows: Vec<AdminInviteRow> = if a.get_invite_tab() == 1 {
        let (filter, search) = (a.get_invite_filter(), a.get_invite_search());
        lists.1.iter().filter(|i| matches(i, filter, &search)).map(|i| row(i, true, now)).collect()
    } else {
        lists.0.iter().map(|i| row(i, false, now)).collect()
    };
    a.set_n_active(lists.0.len() as i32);
    a.set_n_closed(lists.1.len() as i32);
    a.set_invites(model(rows));
}

/// "há 3 horas", "há 23 dias".
pub fn ago(ms: i64) -> String {
    let plural = |n: i64, one: &str, many: &str| format!("há {n} {}", if n == 1 { one } else { many });
    match ms / 60_000 {
        m if m < 1 => "agora há pouco".into(),
        m if m < 60 => plural(m, "minuto", "minutos"),
        m if m < 1440 => plural(m / 60, "hora", "horas"),
        m => plural(m / 1440, "dia", "dias"),
    }
}

/// "18 h 20 min".
pub fn call_time(seconds: i64) -> String {
    match (seconds / 3600, seconds % 3600 / 60) {
        (0, 0) => "menos de 1 min".into(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// 1284 → "1.284".
pub fn thousands(n: i64) -> String {
    let digits = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push('.');
        }
        out.push(c);
    }
    if n < 0 { format!("-{out}") } else { out }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn invite(uses_left: i32, max: i32) -> AdminInvite {
        AdminInvite { code: "abc".into(), created_by_name: "Cadu".into(), created_by_username: Some("cadu".into()), uses_left, max_uses: max, created_at: 0, email: None, expires_at: Some(7 * 86_400_000), account_hours: None, used_by: Vec::new(), revoked_by: None, revoked_at: None }
    }

    #[test]
    fn situacao_dos_encerrados() {
        assert_eq!(status(&invite(0, 1)), ("Usado 1/1".into(), 1, 1));
        assert_eq!(status(&invite(0, 2)), ("Esgotado 2/2".into(), 3, 1));
        assert_eq!(status(&invite(7, 10)), ("Venceu 3/10".into(), 0, 3));
        assert_eq!(status(&AdminInvite { revoked_at: Some(1), ..invite(5, 5) }), ("Apagado 0/5".into(), 2, 2));
        assert_eq!(validity(&invite(1, 1)), "valia 7 dias");
    }

    #[test]
    fn busca_por_quem_usou() {
        let i = AdminInvite { used_by: vec![InviteUse { username: "ana".into(), name: "Ana Luz".into(), at: 1 }], ..invite(0, 1) };
        assert!(matches(&i, 1, "luz"));
        assert!(!matches(&i, 2, ""));
        assert!(!matches(&i, 0, "bia"));
    }

    #[test]
    fn textos_da_atividade() {
        assert_eq!(ago(3 * 3_600_000), "há 3 horas");
        assert_eq!(ago(86_400_000), "há 1 dia");
        assert_eq!(call_time(18 * 3600 + 20 * 60), "18 h 20 min");
        assert_eq!(thousands(1_284_000), "1.284.000");
        assert_eq!(thousands(84), "84");
    }
}
