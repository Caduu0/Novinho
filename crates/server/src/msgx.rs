//! Ações rápidas nas mensagens: reagir, responder (citação) e fixar.

use std::collections::HashMap;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
    Json, Router,
};
use novinho_proto::*;

use crate::api::{channel_guild, channel_label, require};
use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::Auth;
use crate::extras::{publish_channel, require_view};

const MAX_PINS: i64 = 50;
const MAX_EMOJIS_PER_MESSAGE: i64 = 20;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/channels/{id}/messages/{mid}/reactions", post(toggle_reaction))
        .route("/channels/{id}/messages/{mid}/pin", put(pin_message).delete(unpin_message))
        .route("/channels/{id}/pins", get(list_pins))
}

fn snippet(text: &str) -> String {
    let one_line: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > 120 {
        format!("{}…", one_line.chars().take(120).collect::<String>())
    } else {
        one_line
    }
}

/// Preenche respostas, reações e "fixada" das mensagens (todas do mesmo canal).
pub async fn fill(st: &AppState, msgs: &mut [Message]) -> AppResult<()> {
    if msgs.is_empty() {
        return Ok(());
    }
    let ids: Vec<i64> = msgs.iter().map(|m| m.id).collect();

    let rows: Vec<(i64, Option<i64>, Option<i64>)> =
        sqlx::query_as("SELECT id, reply_to, pinned_at FROM messages WHERE id = ANY($1)").bind(&ids).fetch_all(&st.db).await?;
    let meta: HashMap<i64, (Option<i64>, Option<i64>)> = rows.into_iter().map(|(i, r, p)| (i, (r, p))).collect();

    let targets: Vec<i64> = meta.values().filter_map(|(r, _)| *r).collect();
    let mut refs: HashMap<i64, ReplyRef> = HashMap::new();
    if !targets.is_empty() {
        let orig: Vec<(i64, String, Option<String>, Option<String>, Option<String>, bool)> = sqlx::query_as(
            "SELECT m.id, m.content, u.username, u.display_name, \
                    (SELECT name FROM media WHERE message_id = m.id AND trashed_at IS NULL ORDER BY created_at, id LIMIT 1), \
                    (m.edited_at IS NOT NULL) \
             FROM messages m LEFT JOIN users u ON u.id = m.author_id WHERE m.id = ANY($1)",
        )
        .bind(&targets)
        .fetch_all(&st.db)
        .await?;
        for (id, content, username, display, file, edited) in orig {
            let text = novinho_proto::reply_snippet(&content, file.as_deref());
            refs.insert(
                id,
                ReplyRef {
                    id,
                    edited,
                    username: username.unwrap_or_else(|| "removido".into()),
                    author_name: display.unwrap_or_else(|| "removido".into()),
                    snippet: text,
                    missing: false,
                },
            );
        }
    }

    let rx: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT message_id, emoji, user_id FROM message_reactions WHERE message_id = ANY($1) ORDER BY created_at, user_id",
    )
    .bind(&ids)
    .fetch_all(&st.db)
    .await?;
    let mut by_msg: HashMap<i64, Vec<ReactionGroup>> = HashMap::new();
    for (mid, emoji, uid) in rx {
        let groups = by_msg.entry(mid).or_default();
        match groups.iter_mut().find(|g| g.emoji == emoji) {
            Some(g) => g.users.push(uid),
            None => groups.push(ReactionGroup { emoji, users: vec![uid] }),
        }
    }

    for m in msgs.iter_mut() {
        if let Some((reply, pinned)) = meta.get(&m.id) {
            m.pinned = pinned.is_some();
            m.reply_to = reply.map(|rid| {
                refs.get(&rid).cloned().unwrap_or(ReplyRef { id: rid, missing: true, ..Default::default() })
            });
        }
        m.reactions = by_msg.remove(&m.id).unwrap_or_default();
    }
    Ok(())
}

/// Confere que a mensagem existe nesse canal.
async fn message_in_channel(st: &AppState, cid: Id, mid: Id) -> AppResult<()> {
    let r: Option<(i32,)> =
        sqlx::query_as("SELECT 1 FROM messages WHERE id = $1 AND channel_id = $2").bind(mid).bind(cid).fetch_optional(&st.db).await?;
    r.map(|_| ()).ok_or(AppError::NotFound)
}

async fn publish_meta(st: &AppState, gid: Id, cid: Id, mid: Id) -> AppResult<()> {
    let rx: Vec<(String, i64)> =
        sqlx::query_as("SELECT emoji, user_id FROM message_reactions WHERE message_id = $1 ORDER BY created_at, user_id")
            .bind(mid)
            .fetch_all(&st.db)
            .await?;
    let mut groups: Vec<ReactionGroup> = Vec::new();
    for (emoji, uid) in rx {
        match groups.iter_mut().find(|g| g.emoji == emoji) {
            Some(g) => g.users.push(uid),
            None => groups.push(ReactionGroup { emoji, users: vec![uid] }),
        }
    }
    let pinned: Option<(Option<i64>,)> = sqlx::query_as("SELECT pinned_at FROM messages WHERE id = $1").bind(mid).fetch_optional(&st.db).await?;
    let pinned = pinned.and_then(|p| p.0).is_some();
    publish_channel(st, gid, cid, &Event::MessageMeta { guild_id: gid, channel_id: cid, message_id: mid, reactions: groups, pinned }).await;
    Ok(())
}

fn valid_emoji(e: &str) -> bool {
    let e = e.trim();
    !e.is_empty() && e.len() <= 32 && e.chars().count() <= 8 && !e.chars().any(|c| c.is_control() || c.is_ascii_alphanumeric() || c == ' ')
}

/// Reage com um emoji; repetir o mesmo emoji tira a reação.
async fn toggle_reaction(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path((cid, mid)): Path<(Id, Id)>,
    Json(req): Json<ReactReq>,
) -> AppResult<StatusCode> {
    let gid = channel_guild(&st, cid, u.id).await?;
    require_view(&st, &u, cid).await?;
    message_in_channel(&st, cid, mid).await?;
    crate::dm::require_unblocked(&st, cid).await?;
    let emoji = req.emoji.trim().to_string();
    if !valid_emoji(&emoji) {
        return Err(AppError::BadRequest("emoji inválido"));
    }
    let del = sqlx::query("DELETE FROM message_reactions WHERE message_id = $1 AND user_id = $2 AND emoji = $3")
        .bind(mid)
        .bind(u.id)
        .bind(&emoji)
        .execute(&st.db)
        .await?;
    if del.rows_affected() == 0 {
        let (kinds,): (i64,) =
            sqlx::query_as("SELECT count(DISTINCT emoji) FROM message_reactions WHERE message_id = $1").bind(mid).fetch_one(&st.db).await?;
        let exists: Option<(i32,)> =
            sqlx::query_as("SELECT 1 FROM message_reactions WHERE message_id = $1 AND emoji = $2 LIMIT 1").bind(mid).bind(&emoji).fetch_optional(&st.db).await?;
        if exists.is_none() && kinds >= MAX_EMOJIS_PER_MESSAGE {
            return Err(AppError::BadRequest("essa mensagem já tem emojis demais"));
        }
        sqlx::query("INSERT INTO message_reactions (message_id, user_id, emoji, created_at) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
            .bind(mid)
            .bind(u.id)
            .bind(&emoji)
            .bind(now_ms())
            .execute(&st.db)
            .await?;
    }
    publish_meta(&st, gid, cid, mid).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_pin(st: &AppState, u: &User, cid: Id, mid: Id, pin: bool) -> AppResult<StatusCode> {
    let gid = channel_guild(st, cid, u.id).await?;
    require_view(st, u, cid).await?;
    // na conversa direta os dois fixam, e o texto não vai para os Logs
    let direct = crate::dm::pair_of(st, cid).await?.is_some();
    if direct {
        crate::dm::require_unblocked(st, cid).await?;
    } else {
        require(st, u, Perm::ManageMessages).await?;
    }
    message_in_channel(st, cid, mid).await?;
    if pin {
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM messages WHERE channel_id = $1 AND pinned_at IS NOT NULL").bind(cid).fetch_one(&st.db).await?;
        if n >= MAX_PINS {
            return Err(AppError::BadRequest("esse canal já tem 50 mensagens fixadas"));
        }
        sqlx::query("UPDATE messages SET pinned_at = $2, pinned_by = $3 WHERE id = $1 AND pinned_at IS NULL")
            .bind(mid)
            .bind(now_ms())
            .bind(u.id)
            .execute(&st.db)
            .await?;
    } else {
        sqlx::query("UPDATE messages SET pinned_at = NULL, pinned_by = NULL WHERE id = $1").bind(mid).execute(&st.db).await?;
    }
    let label = channel_label(st, cid).await;
    let (text,): (String,) = sqlx::query_as("SELECT content FROM messages WHERE id = $1").bind(mid).fetch_one(&st.db).await?;
    if !direct {
        audit::record(st, Some(u), if pin { "message_pin" } else { "message_unpin" }, &label, &snippet(&text)).await;
    }
    publish_meta(st, gid, cid, mid).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn pin_message(State(st): State<AppState>, Auth(u): Auth, Path((cid, mid)): Path<(Id, Id)>) -> AppResult<StatusCode> {
    set_pin(&st, &u, cid, mid, true).await
}

async fn unpin_message(State(st): State<AppState>, Auth(u): Auth, Path((cid, mid)): Path<(Id, Id)>) -> AppResult<StatusCode> {
    set_pin(&st, &u, cid, mid, false).await
}

/// Mensagens fixadas do canal, da mais recente fixação para a mais antiga.
async fn list_pins(State(st): State<AppState>, Auth(u): Auth, Path(cid): Path<Id>) -> AppResult<Json<Vec<Message>>> {
    let gid = channel_guild(&st, cid, u.id).await?;
    require_view(&st, &u, cid).await?;
    let rows: Vec<(i64, Option<i64>, String, i64, Option<String>, Option<String>, Option<String>, bool)> = sqlx::query_as(
        "SELECT m.id, m.author_id, m.content, m.created_at, u.username, u.display_name, u.role, (m.edited_at IS NOT NULL) \
         FROM messages m LEFT JOIN users u ON u.id = m.author_id \
         WHERE m.channel_id = $1 AND m.pinned_at IS NOT NULL ORDER BY m.pinned_at DESC LIMIT 50",
    )
    .bind(cid)
    .fetch_all(&st.db)
    .await?;
    let mut out: Vec<Message> = rows
        .into_iter()
        .map(|(id, aid, content, created_at, username, display_name, role, edited)| Message {
            id,
            channel_id: cid,
            guild_id: gid,
            author: User {
                id: aid.unwrap_or(0),
                username: username.unwrap_or_else(|| "removido".into()),
                display_name: display_name.unwrap_or_else(|| "removido".into()),
                role: Role::parse(role.as_deref().unwrap_or("member")),
                avatar: None,
            },
            content,
            created_at,
            edited,
            attachment: None,
            attachments: Vec::new(),
            reply_to: None,
            reactions: Vec::new(),
            pinned: true,
        })
        .collect();
    crate::media::load_attachments(&st, &mut out).await?;
    fill(&st, &mut out).await?;
    Ok(Json(out))
}
