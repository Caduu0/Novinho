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

/// E-mail de quem quer receber avisos (`None`: sem e-mail ou avisos desligados).
pub async fn address_of(st: &AppState, user: Id) -> Option<String> {
    let r: Option<(Option<String>, bool)> =
        sqlx::query_as("SELECT email, email_notify FROM users WHERE id = $1").bind(user).fetch_optional(&st.db).await.ok().flatten();
    match r {
        Some((Some(e), true)) => Some(e),
        _ => None,
    }
}

/// Manda em segundo plano; sem SMTP não faz nada. `title` e `text` são texto puro.
pub fn send_to(st: &AppState, to: String, title: &str, text: &str) {
    let Some(mailer) = st.mailer.clone() else { return };
    let link = format!("{}/download", st.public_url);
    let note = "Aviso sobre a sua conta. Para não receber mais, abra o Novinho em Configurações > Notificações.";
    let html = email_html(&st.public_url, &esc(title), &esc(text), "Abrir o Novinho", &link, note);
    let body = format!("{title}\n\n{text}\n\n{note}");
    let subject = format!("Novinho: {title}");
    tokio::spawn(async move {
        if let Err(e) = mailer.send_html(&to, &subject, body, html).await {
            eprintln!("falha ao enviar aviso por e-mail: {e}");
        }
    });
}

/// Aviso para a pessoa `user`, se ela tem e-mail e quer receber.
pub async fn account(st: &AppState, user: Id, title: &str, text: &str) {
    if st.mailer.is_none() {
        return;
    }
    if let Some(to) = address_of(st, user).await {
        send_to(st, to, title, text);
    }
}
