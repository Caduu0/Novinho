//! Avisos importantes por e-mail (conta e segurança) e a preferência de recebê-los.

use axum::{extract::State, http::StatusCode, routing::get, Json, Router};
use novinho_proto::{Id, NotifyPrefs};

use crate::api::{email_html, esc};
use crate::app::{AppResult, AppState};
use crate::auth::Auth;

pub fn router() -> Router<AppState> {
    Router::new().route("/me/notifications", get(get_prefs).put(put_prefs))
}

async fn get_prefs(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<NotifyPrefs>> {
    let (email,): (bool,) = sqlx::query_as("SELECT email_notify FROM users WHERE id = $1").bind(u.id).fetch_one(&st.db).await?;
    Ok(Json(NotifyPrefs { email, smtp: st.mailer.is_some() }))
}

async fn put_prefs(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<NotifyPrefs>) -> AppResult<StatusCode> {
    sqlx::query("UPDATE users SET email_notify = $2 WHERE id = $1").bind(u.id).bind(req.email).execute(&st.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Tipo do aviso. Os de segurança chegam SEMPRE: quem invadiu uma conta não pode desligá-los.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// Senha, e-mail ou conta excluída.
    Security,
    /// Conta desativada ou reativada (chega sempre, mas não em rajada).
    Status,
    /// Mudança de cargo: a pessoa pode desligar.
    Role,
}

pub fn wanted(kind: Kind, opted_in: bool) -> bool {
    kind != Kind::Role || opted_in
}

/// Assunto usado para segurar avisos repetidos (`None`: nunca segura).
pub fn throttle_key<'a>(kind: Kind, title: &'a str) -> Option<&'a str> {
    match kind {
        Kind::Security => None,
        Kind::Status => Some(title),
        Kind::Role => Some("cargos"),
    }
}

/// E-mail para onde mandar um aviso deste tipo (`None`: sem e-mail, ou aviso opcional desligado).
pub async fn address_of(st: &AppState, user: Id, kind: Kind) -> Option<String> {
    let r: Option<(Option<String>, bool)> =
        sqlx::query_as("SELECT email, email_notify FROM users WHERE id = $1").bind(user).fetch_optional(&st.db).await.ok().flatten();
    match r {
        Some((Some(e), opted_in)) if wanted(kind, opted_in) => Some(e),
        _ => None,
    }
}

/// Manda em segundo plano; sem SMTP não faz nada. `title` e `text` são texto puro.
pub fn send_to(st: &AppState, to: String, title: &str, text: &str) {
    let Some(mailer) = st.mailer.clone() else { return };
    let link = format!("{}/download", st.public_url);
    let note = "Aviso sobre a sua conta no Novinho. Se não foi você, fale com um administrador.";

    let html = email_html(&st.public_url, &esc(title), &esc(text), "Abrir o Novinho", &link, note);
    let body = format!("{title}\n\n{text}\n\n{note}");
    let subject = format!("Novinho: {title}");
    tokio::spawn(async move {
        if let Err(e) = mailer.send_html(&to, &subject, body, html).await {
            eprintln!("falha ao enviar aviso por e-mail: {e}");
        }
    });
}

/// Aviso para a pessoa `user`, conforme o tipo e a preferência dela.
pub async fn account(st: &AppState, user: Id, kind: Kind, title: &str, text: &str) {
    if st.mailer.is_none() {
        return;
    }
    if throttle_key(kind, title).is_some_and(|k| !st.mails.allow(user, k, crate::app::now_ms())) {
        return;
    }
    if let Some(to) = address_of(st, user, kind).await {

        send_to(st, to, title, text);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn security_notices_cannot_be_turned_off() {
        assert!(wanted(Kind::Security, false));
        assert!(wanted(Kind::Status, false));
        assert_eq!(throttle_key(Kind::Security, "senha"), None);
        assert_eq!(throttle_key(Kind::Role, "a"), throttle_key(Kind::Role, "b"));

        assert!(!wanted(Kind::Role, false));
        assert!(wanted(Kind::Role, true));
    }
}
