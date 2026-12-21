//! Atividade das contas: última vez online, tempo em chamada e o resumo da aba Atividade do admin.

use std::time::Duration;

use axum::{
    extract::{Path, State},
    Json,
};
use novinho_proto::{Id, InviteUse, Perm, Role, User, UserActivity, WEB_DEVICE, WEB_DEVICE_MOBILE, WEB_DEVICE_PC};

use crate::{
    api::perms_of,
    app::{now_ms, AppError, AppResult, AppState},
    auth::Auth,
};

/// De quanto em quanto tempo vai para o banco (se o servidor cair, perde no máximo isso).
const EVERY: Duration = Duration::from_secs(60);

/// Grava o tempo em chamada acumulado e marca quem está online agora.
pub async fn flush(st: &AppState) -> sqlx::Result<()> {
    for (user, ms) in st.presence.drain_call_time() {
        sqlx::query("UPDATE users SET call_ms = call_ms + $2 WHERE id = $1").bind(user).bind(ms).execute(&st.db).await?;
    }
    let online: Vec<Id> = st.presence.online_ids().into_iter().collect();
    sqlx::query("UPDATE users SET last_online = $2 WHERE id = ANY($1)").bind(&online).bind(now_ms()).execute(&st.db).await?;
    Ok(())
}

pub fn spawn(st: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        loop {
            tick.tick().await;
            if let Err(e) = flush(&st).await {
                eprintln!("atividade: {e}");
            }
        }
    });
}

pub async fn user_activity(State(st): State<AppState>, Auth(u): Auth, Path(username): Path<String>) -> AppResult<Json<UserActivity>> {
    crate::api::require_any_admin(&st, &u).await?;
    flush(&st).await?;
    type Row = (i64, String, String, String, i64, Option<i64>, i64, bool);
    let row: Option<Row> = sqlx::query_as(
        "SELECT id, username, display_name, role, created_at, last_online, call_ms, totp_enabled FROM users WHERE lower(username) = lower($1)",
    )
    .bind(&username)
    .fetch_optional(&st.db)
    .await?;
    let Some((id, username, display_name, role, created_at, last_online, call_ms, two_factor)) = row else {
        return Err(AppError::NotFound);
    };
    let target = User { id, username, display_name, role: Role::parse(&role), avatar: None };
    // conversas diretas ficam de fora, como no resto do painel
    let (messages,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM messages m WHERE m.author_id = $1 AND NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = m.channel_id)",
    )
    .bind(id)
    .fetch_one(&st.db)
    .await?;
    let (files, file_bytes): (i64, i64) = sqlx::query_as(
        "SELECT count(*), coalesce(sum(octet_length(data)), 0)::bigint FROM media m WHERE m.owner_id = $1 AND m.kind = 'chat' \
         AND NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = m.channel_id)",
    )
    .bind(id)
    .fetch_one(&st.db)
    .await?;
    let (sessions,): (i64,) = sqlx::query_as("SELECT count(*) FROM sessions WHERE user_id = $1 AND (expires_at IS NULL OR expires_at > $2)")
        .bind(id)
        .bind(now_ms())
        .fetch_one(&st.db)
        .await?;
    // por onde entrou por último: pelo aparelho da sessão usada mais recentemente (o nome em si não sai daqui)
    let last_dev: Option<(Option<String>,)> =
        sqlx::query_as("SELECT device FROM sessions WHERE user_id = $1 ORDER BY COALESCE(last_seen, created_at) DESC LIMIT 1")
            .bind(id)
            .fetch_optional(&st.db)
            .await?;
    let last_platform = platform_of_device(last_dev.and_then(|d| d.0).as_deref());
    let can_invite = perms_of(&st, &target).await?.contains(&Perm::CreateInvites);
    let invited: Vec<(String, Option<String>, i64)> = sqlx::query_as(
        "SELECT iu.username, p.display_name, iu.used_at FROM invite_uses iu JOIN invites i ON i.code = iu.code \
         LEFT JOIN users p ON p.id = iu.user_id WHERE i.created_by = $1 ORDER BY iu.used_at",
    )
    .bind(id)
    .fetch_all(&st.db)
    .await?;
    // quem convidou: pelo histórico de usos; se faltar, pelo log antigo "invite_use"; sem criador
    // (convite inicial do sistema ou conta que criou o convite foi excluída) diz isso em vez de "—"
    let who = "coalesce(c.display_name, CASE WHEN i.created_by IS NULL THEN 'Convite inicial do sistema' ELSE 'Conta excluída' END)";
    let mut invited_by: Option<(String,)> = sqlx::query_as(&format!(
        "SELECT {who} FROM invite_uses iu JOIN invites i ON i.code = iu.code LEFT JOIN users c ON c.id = i.created_by \
         WHERE iu.user_id = $1 ORDER BY iu.used_at LIMIT 1"
    ))
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    if invited_by.is_none() {
        invited_by = sqlx::query_as(&format!(
            "SELECT {who} FROM audit_log a JOIN invites i ON i.code = a.target LEFT JOIN users c ON c.id = i.created_by \
             WHERE a.action = 'invite_use' AND a.actor_id = $1 ORDER BY a.ts LIMIT 1"
        ))
        .bind(id)
        .fetch_optional(&st.db)
        .await?;
    }
    Ok(Json(UserActivity {
        created_at,
        last_online,
        online: st.presence.online_ids().contains(&id),
        messages,
        files,
        file_bytes,
        call_seconds: call_ms / 1000,
        can_invite,
        invited: invited.into_iter().map(|(username, name, at)| InviteUse { name: name.unwrap_or_else(|| username.clone()), username, at }).collect(),
        invited_by: invited_by.map(|r| r.0),
        sessions,
        two_factor,
        remote_allowed: crate::remote::allowed(&st, &target).await?,
        remote_locked: target.role == Role::Owner,
        last_platform,
    }))
}

/// Nome do aparelho da sessão -> "mobile" / "pc" / "web" (site), "app" (app de PC) ou "" (sem registro).
pub fn platform_of_device(device: Option<&str>) -> String {
    match device {
        None | Some("") => "",
        Some(WEB_DEVICE_MOBILE) => "mobile",
        Some(WEB_DEVICE_PC) => "pc",
        Some(WEB_DEVICE) => "web",
        Some(_) => "app",
    }
    .to_string()
}
