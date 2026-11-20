use axum::{
    extract::{Path, Query, State},
    routing::{get, post, put},
    Json, Router,
};
use novinho_proto::*;
use rand::{distributions::Alphanumeric, Rng};
use serde::Deserialize;

use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::auth::{self, Auth};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/me", get(me))
        // Convites de CONTA: só admins do Novinho.
        .route("/admin/invites", post(create_account_invite))
        .route("/admin/users/{username}/admin", put(set_admin))
        // Convites de SERVIDOR: qualquer membro; só para quem já tem conta.
        .route("/guilds/{id}/invites", post(create_guild_invite))
        .route("/invites/{code}/join", post(join_invite))
        .route("/guilds", get(list_guilds).post(create_guild))
        .route("/guilds/{id}/channels", get(list_channels).post(create_channel))
        .route("/guilds/{id}/members", get(list_members))
        .route("/channels/{id}/voice-token", post(voice_token))
        .route(
            "/channels/{id}/messages",
            get(list_messages).post(send_message),
        )
}

async fn health() -> Json<Health> {
    Json(Health {
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

// ---------- helpers ----------

pub async fn is_member(state: &AppState, guild_id: Id, user_id: Id) -> AppResult<bool> {
    let r: Option<(i32,)> =
        sqlx::query_as("SELECT 1 FROM guild_members WHERE guild_id = $1 AND user_id = $2")
            .bind(guild_id)
            .bind(user_id)
            .fetch_optional(&state.db)
            .await?;
    Ok(r.is_some())
}

async fn require_member(state: &AppState, guild_id: Id, user_id: Id) -> AppResult<()> {
    if is_member(state, guild_id, user_id).await? {
        Ok(())
    } else {
        // Não revela se a guild existe.
        Err(AppError::NotFound)
    }
}

async fn require_admin(state: &AppState, guild_id: Id, user_id: Id) -> AppResult<()> {
    let r: Option<(String,)> =
        sqlx::query_as("SELECT role FROM guild_members WHERE guild_id = $1 AND user_id = $2")
            .bind(guild_id)
            .bind(user_id)
            .fetch_optional(&state.db)
            .await?;
    match r {
        None => Err(AppError::NotFound),
        Some((role,)) if role == "owner" || role == "admin" => Ok(()),
        Some(_) => Err(AppError::Forbidden),
    }
}

fn valid_username(s: &str) -> bool {
    (2..=32).contains(&s.chars().count())
        && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

fn valid_name(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().count() <= 64
}

// ---------- auth ----------

async fn register(
    State(st): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> AppResult<Json<AuthResp>> {
    if !valid_username(&req.username) {
        return Err(AppError::BadRequest("usuário inválido (2-32, letras/números/_/.)"));
    }
    if req.password.chars().count() < 8 || req.password.len() > 256 {
        return Err(AppError::BadRequest("senha deve ter de 8 a 256 caracteres"));
    }
    let hash = auth::hash_password(req.password).await?;
    let id = st.ids.next();
    let mut tx = st.db.begin().await?;

    // Só convite de conta (emitido por admin) cria conta.
    let inv: Option<(String,)> = sqlx::query_as(
        "UPDATE invites SET uses_left = uses_left - 1 \
         WHERE code = $1 AND uses_left > 0 AND kind = 'account' RETURNING code",
    )
    .bind(&req.invite)
    .fetch_optional(&mut *tx)
    .await?;
    if inv.is_none() {
        return Err(AppError::BadRequest("convite inválido ou esgotado"));
    }

    // O primeiro usuário do sistema (convite inicial) vira admin.
    let ins = sqlx::query(
        "INSERT INTO users (id, username, display_name, password_hash, created_at, is_admin) \
         VALUES ($1, $2, $2, $3, $4, NOT EXISTS (SELECT 1 FROM users))",
    )
    .bind(id)
    .bind(&req.username)
    .bind(&hash)
    .bind(now_ms())
    .execute(&mut *tx)
    .await;
    if let Err(sqlx::Error::Database(e)) = &ins {
        if e.is_unique_violation() {
            return Err(AppError::Conflict("usuário já existe"));
        }
    }
    ins?;
    let (is_admin,): (bool,) = sqlx::query_as("SELECT is_admin FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;

    let user = User {
        id,
        username: req.username.clone(),
        display_name: req.username,
        is_admin,
    };
    let token = auth::create_session(&st, id).await?;
    Ok(Json(AuthResp { token, user }))
}

async fn login(
    State(st): State<AppState>,
    Json(req): Json<LoginReq>,
) -> AppResult<Json<AuthResp>> {
    let row: Option<(i64, String, String, bool, String)> = sqlx::query_as(
        "SELECT id, username, display_name, is_admin, password_hash FROM users WHERE lower(username) = lower($1)",
    )
    .bind(&req.username)
    .fetch_optional(&st.db)
    .await?;
    let Some((id, username, display_name, is_admin, hash)) = row else {
        return Err(AppError::Unauthorized);
    };
    if !auth::verify_password(req.password, hash).await {
        return Err(AppError::Unauthorized);
    }
    let token = auth::create_session(&st, id).await?;
    Ok(Json(AuthResp {
        token,
        user: User { id, username, display_name, is_admin },
    }))
}

async fn me(Auth(u): Auth) -> Json<User> {
    Json(u)
}

// ---------- invites ----------

async fn insert_invite(
    st: &AppState,
    kind: &str,
    guild_id: Option<Id>,
    creator: Id,
    uses: Option<i32>,
) -> AppResult<Json<InviteResp>> {
    let code: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(10)
        .map(char::from)
        .collect();
    sqlx::query(
        "INSERT INTO invites (code, guild_id, created_by, uses_left, created_at, kind) \
         VALUES ($1,$2,$3,$4,$5,$6)",
    )
    .bind(&code)
    .bind(guild_id)
    .bind(creator)
    .bind(uses.unwrap_or(1).clamp(1, 100))
    .bind(now_ms())
    .bind(kind)
    .execute(&st.db)
    .await?;
    Ok(Json(InviteResp { code }))
}

/// Convite para CRIAR conta: só admin do Novinho.
async fn create_account_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<CreateInviteReq>,
) -> AppResult<Json<InviteResp>> {
    if !u.is_admin {
        return Err(AppError::Forbidden);
    }
    insert_invite(&st, "account", None, u.id, req.uses).await
}

/// Convite para entrar num servidor: qualquer membro; quem usa já precisa ter conta.
async fn create_guild_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
    Json(req): Json<CreateInviteReq>,
) -> AppResult<Json<InviteResp>> {
    require_member(&st, gid, u.id).await?;
    insert_invite(&st, "guild", Some(gid), u.id, req.uses).await
}

/// Promove/rebaixa um admin do Novinho. Ninguém tira o próprio admin.
async fn set_admin(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
    Json(req): Json<SetAdminReq>,
) -> AppResult<Json<User>> {
    if !u.is_admin {
        return Err(AppError::Forbidden);
    }
    let row: Option<(i64, String, String)> = sqlx::query_as(
        "UPDATE users SET is_admin = $2 WHERE lower(username) = lower($1) AND id <> $3 \
         RETURNING id, username, display_name",
    )
    .bind(&username)
    .bind(req.admin)
    .bind(u.id)
    .fetch_optional(&st.db)
    .await?;
    row.map(|(id, username, display_name)| {
        Json(User { id, username, display_name, is_admin: req.admin })
    })
    .ok_or(AppError::NotFound)
}

/// Usuário já cadastrado entra num servidor por convite.
async fn join_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(code): Path<String>,
) -> AppResult<Json<Guild>> {
    let mut tx = st.db.begin().await?;
    let inv: Option<(Option<i64>,)> = sqlx::query_as(
        "UPDATE invites SET uses_left = uses_left - 1 \
         WHERE code = $1 AND uses_left > 0 AND kind = 'guild' RETURNING guild_id",
    )
    .bind(&code)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((Some(gid),)) = inv else {
        return Err(AppError::BadRequest("convite inválido ou esgotado"));
    };
    let res = sqlx::query(
        "INSERT INTO guild_members (guild_id, user_id, joined_at) VALUES ($1,$2,$3) ON CONFLICT DO NOTHING",
    )
    .bind(gid)
    .bind(u.id)
    .bind(now_ms())
    .execute(&mut *tx)
    .await?;
    let g: (i64, String, i64) = sqlx::query_as("SELECT id, name, owner_id FROM guilds WHERE id = $1")
        .bind(gid)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;
    if res.rows_affected() > 0 {
        st.publish(gid, Some(u.id), &Event::MemberJoin { guild_id: gid, user: u });
    }
    Ok(Json(Guild { id: g.0, name: g.1, owner_id: g.2 }))
}

// ---------- guilds / channels ----------

async fn list_guilds(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<Guild>>> {
    let rows: Vec<(i64, String, i64)> = sqlx::query_as(
        "SELECT g.id, g.name, g.owner_id FROM guilds g \
         JOIN guild_members m ON m.guild_id = g.id WHERE m.user_id = $1 ORDER BY g.id",
    )
    .bind(u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, owner_id)| Guild { id, name, owner_id })
            .collect(),
    ))
}

async fn create_guild(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<CreateGuildReq>,
) -> AppResult<Json<Guild>> {
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let gid = st.ids.next();
    let now = now_ms();
    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO guilds (id, name, owner_id, created_at) VALUES ($1,$2,$3,$4)")
        .bind(gid)
        .bind(req.name.trim())
        .bind(u.id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO guild_members (guild_id, user_id, role, joined_at) VALUES ($1,$2,'owner',$3)")
        .bind(gid)
        .bind(u.id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    for (name, kind) in [("geral", "text"), ("Voz", "voice")] {
        sqlx::query("INSERT INTO channels (id, guild_id, name, kind, created_at) VALUES ($1,$2,$3,$4,$5)")
            .bind(st.ids.next())
            .bind(gid)
            .bind(name)
            .bind(kind)
            .bind(now)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(Json(Guild { id: gid, name: req.name.trim().to_string(), owner_id: u.id }))
}

async fn list_channels(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Vec<Channel>>> {
    require_member(&st, gid, u.id).await?;
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, name, kind FROM channels WHERE guild_id = $1 ORDER BY id")
            .bind(gid)
            .fetch_all(&st.db)
            .await?;
    Ok(Json(
        rows.into_iter()
            .filter_map(|(id, name, kind)| {
                ChannelKind::parse(&kind).map(|kind| Channel { id, guild_id: gid, name, kind })
            })
            .collect(),
    ))
}

async fn create_channel(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
    Json(req): Json<CreateChannelReq>,
) -> AppResult<Json<Channel>> {
    require_admin(&st, gid, u.id).await?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let ch = Channel {
        id: st.ids.next(),
        guild_id: gid,
        name: req.name.trim().to_string(),
        kind: req.kind,
    };
    sqlx::query("INSERT INTO channels (id, guild_id, name, kind, created_at) VALUES ($1,$2,$3,$4,$5)")
        .bind(ch.id)
        .bind(gid)
        .bind(&ch.name)
        .bind(ch.kind.as_str())
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    st.publish(gid, None, &Event::ChannelCreate(ch.clone()));
    Ok(Json(ch))
}

async fn list_members(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Vec<User>>> {
    require_member(&st, gid, u.id).await?;
    let rows: Vec<(i64, String, String, bool)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.is_admin FROM users u \
         JOIN guild_members m ON m.user_id = u.id WHERE m.guild_id = $1 ORDER BY u.id",
    )
    .bind(gid)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, username, display_name, is_admin)| User { id, username, display_name, is_admin })
            .collect(),
    ))
}

// ---------- voz (LiveKit) ----------

#[derive(serde::Serialize)]
struct LkVideoGrant {
    room: String,
    #[serde(rename = "roomJoin")]
    room_join: bool,
    #[serde(rename = "canPublish")]
    can_publish: bool,
    #[serde(rename = "canSubscribe")]
    can_subscribe: bool,
}

#[derive(serde::Serialize)]
struct LkClaims {
    iss: String,
    sub: String,
    name: String,
    nbf: i64,
    exp: i64,
    video: LkVideoGrant,
}

/// Token LiveKit (JWT HS256) para entrar na sala do canal de voz. A sala é o ID do canal.
async fn voice_token(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
) -> AppResult<Json<VoiceTokenResp>> {
    let Some(lk) = st.livekit.clone() else {
        return Err(AppError::Unavailable("voz indisponível"));
    };
    let r: Option<(String,)> = sqlx::query_as(
        "SELECT c.kind FROM channels c \
         JOIN guild_members m ON m.guild_id = c.guild_id AND m.user_id = $2 WHERE c.id = $1",
    )
    .bind(cid)
    .bind(u.id)
    .fetch_optional(&st.db)
    .await?;
    match r {
        None => return Err(AppError::NotFound),
        Some((k,)) if k != "voice" => return Err(AppError::BadRequest("canal não é de voz")),
        Some(_) => {}
    }
    let now = now_ms() / 1000;
    let claims = LkClaims {
        iss: lk.api_key.clone(),
        sub: u.id.to_string(),
        name: u.display_name,
        nbf: now,
        exp: now + 6 * 3600,
        video: LkVideoGrant {
            room: cid.to_string(),
            room_join: true,
            can_publish: true,
            can_subscribe: true,
        },
    };
    let token = jsonwebtoken::encode(
        &jsonwebtoken::Header::default(), // HS256
        &claims,
        &jsonwebtoken::EncodingKey::from_secret(lk.api_secret.as_bytes()),
    )
    .map_err(|e| AppError::Internal(e.to_string()))?;
    Ok(Json(VoiceTokenResp { url: lk.url.clone(), token }))
}

// ---------- messages ----------

/// Retorna a guild do canal de texto, se o usuário for membro.
async fn channel_guild(st: &AppState, channel_id: Id, user_id: Id) -> AppResult<Id> {
    let r: Option<(i64, String)> = sqlx::query_as(
        "SELECT c.guild_id, c.kind FROM channels c \
         JOIN guild_members m ON m.guild_id = c.guild_id AND m.user_id = $2 WHERE c.id = $1",
    )
    .bind(channel_id)
    .bind(user_id)
    .fetch_optional(&st.db)
    .await?;
    match r {
        None => Err(AppError::NotFound),
        Some((_, kind)) if kind != "text" => Err(AppError::BadRequest("canal não é de texto")),
        Some((g, _)) => Ok(g),
    }
}

#[derive(Deserialize)]
struct MsgQuery {
    before: Option<Id>,
    limit: Option<i64>,
}

async fn list_messages(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    Query(q): Query<MsgQuery>,
) -> AppResult<Json<Vec<Message>>> {
    let gid = channel_guild(&st, cid, u.id).await?;
    let limit = q.limit.unwrap_or(50).clamp(1, 100);
    let rows: Vec<(i64, i64, String, i64, String, String, bool)> = sqlx::query_as(
        "SELECT m.id, m.author_id, m.content, m.created_at, u.username, u.display_name, u.is_admin \
         FROM messages m JOIN users u ON u.id = m.author_id \
         WHERE m.channel_id = $1 AND m.id < $2 ORDER BY m.id DESC LIMIT $3",
    )
    .bind(cid)
    .bind(q.before.unwrap_or(i64::MAX))
    .bind(limit)
    .fetch_all(&st.db)
    .await?;
    let mut out: Vec<Message> = rows
        .into_iter()
        .map(|(id, aid, content, created_at, username, display_name, is_admin)| Message {
            id,
            channel_id: cid,
            guild_id: gid,
            author: User { id: aid, username, display_name, is_admin },
            content,
            created_at,
        })
        .collect();
    out.reverse(); // cronológico
    Ok(Json(out))
}

async fn send_message(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    Json(req): Json<SendMessageReq>,
) -> AppResult<Json<Message>> {
    let gid = channel_guild(&st, cid, u.id).await?;
    let content = req.content.trim();
    if content.is_empty() || content.chars().count() > 4000 {
        return Err(AppError::BadRequest("mensagem vazia ou maior que 4000 caracteres"));
    }
    let msg = Message {
        id: st.ids.next(),
        channel_id: cid,
        guild_id: gid,
        author: u,
        content: content.to_string(),
        created_at: now_ms(),
    };
    sqlx::query("INSERT INTO messages (id, channel_id, author_id, content, created_at) VALUES ($1,$2,$3,$4,$5)")
        .bind(msg.id)
        .bind(cid)
        .bind(msg.author.id)
        .bind(&msg.content)
        .bind(msg.created_at)
        .execute(&st.db)
        .await?;
    st.publish(gid, None, &Event::MessageCreate(msg.clone()));
    Ok(Json(msg))
}
