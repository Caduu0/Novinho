use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::Html,
    routing::{get, post, put},
    Json, Router,
};
use novinho_proto::*;
use rand::{distributions::Alphanumeric, Rng};
use serde::Deserialize;

use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::{self, Auth};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        // Convites de CONTA: só admins do Novinho.
        .route("/admin/invites", get(admin_invites).post(create_account_invite))
        .route("/admin/logs", get(list_logs))
        .route("/admin/overview", get(admin_overview))
        .route("/admin/guilds", get(admin_guilds))
        .route("/admin/guilds/{id}", axum::routing::delete(admin_delete_guild))
        .route("/admin/invites/{code}", axum::routing::delete(admin_revoke_invite))
        .route("/admin/users", get(list_users))
        .route("/admin/users/{username}", axum::routing::delete(delete_user))
        .route("/admin/users/{username}/role", put(set_role))
        // Cada um gerencia a si mesmo.
        .route("/me", get(me).patch(update_me).delete(delete_me))
        .route("/me/password", put(change_password))
        // Convites de SERVIDOR: qualquer membro; só para quem já tem conta.
        .route("/guilds/{id}/invites", post(create_guild_invite))
        .route("/invites/{code}/join", post(join_invite))
        .route("/invites/{code}/preview", get(invite_preview))
        .route("/invite/{code}", get(invite_page))
        .route("/download", get(download_page))
        .route("/guilds/{id}/members/me", axum::routing::delete(leave_guild))
        .route("/guilds", get(list_guilds).post(create_guild))
        .route("/guilds/{id}/channels", get(list_channels).post(create_channel))
        .route("/guilds/{id}/members", get(list_members))
        .route("/guilds/{id}/voice-states", get(voice_states))
        .route("/voice/state", put(set_voice_state))
        .route("/guilds/{id}/categories", get(list_categories).post(create_category))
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

    // O primeiro usuário do sistema (convite inicial) vira DONO; os demais, membros.
    let ins = sqlx::query(
        "INSERT INTO users (id, username, display_name, password_hash, created_at, role) \
         VALUES ($1, $2, $2, $3, $4, \
                 CASE WHEN NOT EXISTS (SELECT 1 FROM users) THEN 'owner' ELSE 'member' END)",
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
    let (role,): (String,) = sqlx::query_as("SELECT role FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    tx.commit().await?;

    let user = User {
        id,
        username: req.username.clone(),
        display_name: req.username,
        role: Role::parse(&role),
        avatar: None,
    };
    let token = auth::create_session(&st, id).await?;
    audit::record(&st, Some(&user), "invite_use", &req.invite, "convite de conta").await;
    audit::record(&st, Some(&user), "register", &user.username, user.role.as_str()).await;
    Ok(Json(AuthResp { token, user }))
}

async fn login(
    State(st): State<AppState>,
    Json(req): Json<LoginReq>,
) -> AppResult<Json<AuthResp>> {
    let row: Option<(i64, String, String, String, String)> = sqlx::query_as(
        "SELECT id, username, display_name, role, password_hash FROM users WHERE lower(username) = lower($1)",
    )
    .bind(&req.username)
    .fetch_optional(&st.db)
    .await?;
    let Some((id, username, display_name, role, hash)) = row else {
        audit::record(&st, None, "login_fail", &req.username, "usuário inexistente").await;
        return Err(AppError::Unauthorized);
    };
    if !auth::verify_password(req.password, hash).await {
        audit::record(&st, None, "login_fail", &req.username, "senha incorreta").await;
        return Err(AppError::Unauthorized);
    }
    let token = auth::create_session(&st, id).await?;
    let user = User { id, username, display_name, role: Role::parse(&role), avatar: None };
    audit::record(&st, Some(&user), "login_ok", &user.username, "").await;
    Ok(Json(AuthResp { token, user }))
}

async fn me(Auth(u): Auth) -> Json<User> {
    Json(u)
}

// ---------- gerenciar a si mesmo (todos os cargos) ----------

async fn update_me(
    State(st): State<AppState>,
    Auth(mut u): Auth,
    Json(req): Json<UpdateMeReq>,
) -> AppResult<Json<User>> {
    if !valid_name(&req.display_name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    u.display_name = req.display_name.trim().to_string();
    sqlx::query("UPDATE users SET display_name = $2 WHERE id = $1")
        .bind(u.id)
        .bind(&u.display_name)
        .execute(&st.db)
        .await?;
    Ok(Json(u))
}

async fn password_hash_of(st: &AppState, id: Id) -> AppResult<String> {
    let (h,): (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&st.db)
        .await?;
    Ok(h)
}

async fn change_password(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<ChangePasswordReq>,
) -> AppResult<Json<Health>> {
    if req.new.chars().count() < 8 || req.new.len() > 256 {
        return Err(AppError::BadRequest("senha deve ter de 8 a 256 caracteres"));
    }
    if !auth::verify_password(req.current, password_hash_of(&st, u.id).await?).await {
        return Err(AppError::Unauthorized);
    }
    let hash = auth::hash_password(req.new).await?;
    let mut tx = st.db.begin().await?;
    sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
        .bind(u.id)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    // Derruba as outras sessões (a atual precisa logar de novo também).
    sqlx::query("DELETE FROM sessions WHERE user_id = $1")
        .bind(u.id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

async fn delete_me(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<DeleteMeReq>,
) -> AppResult<Json<Health>> {
    if !auth::verify_password(req.password, password_hash_of(&st, u.id).await?).await {
        return Err(AppError::Unauthorized);
    }
    remove_user(&st, u.id, u.role).await?;
    audit::record(&st, Some(&u), "user_delete", &u.username, "própria conta").await;
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

/// Apaga a conta. O histórico de mensagens fica (autor vira "removido").
async fn remove_user(st: &AppState, id: Id, role: Role) -> AppResult<()> {
    let owns: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM guilds WHERE owner_id = $1 LIMIT 1")
        .bind(id)
        .fetch_optional(&st.db)
        .await?;
    if owns.is_some() {
        return Err(AppError::Conflict("a conta é dona de servidores; apague-os antes"));
    }
    if role == Role::Owner {
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE role = 'owner'")
            .fetch_one(&st.db)
            .await?;
        if n <= 1 {
            return Err(AppError::Conflict("não dá para remover o único dono"));
        }
    }
    sqlx::query("DELETE FROM users WHERE id = $1").bind(id).execute(&st.db).await?;
    Ok(())
}

// ---------- administração de contas ----------

async fn find_user(st: &AppState, username: &str) -> AppResult<User> {
    let r: Option<(i64, String, String, String)> = sqlx::query_as(
        "SELECT id, username, display_name, role FROM users WHERE lower(username) = lower($1)",
    )
    .bind(username)
    .fetch_optional(&st.db)
    .await?;
    r.map(|(id, username, display_name, role)| User { id, username, display_name, role: Role::parse(&role), avatar: None })
        .ok_or(AppError::NotFound)
}

/// Lista contas: dono e admin veem todas (precisam delas para gerenciar).
async fn list_users(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<User>>> {
    if !u.role.can_invite_accounts() {
        return Err(AppError::Forbidden);
    }
    let rows: Vec<(i64, String, String, String)> =
        sqlx::query_as("SELECT id, username, display_name, role FROM users ORDER BY id")
            .fetch_all(&st.db)
            .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, username, display_name, role)| User { id, username, display_name, role: Role::parse(&role), avatar: None })
            .collect(),
    ))
}

/// Remove a conta de outra pessoa. Dono: qualquer uma. Admin: só membros.
async fn delete_user(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
) -> AppResult<Json<Health>> {
    let target = find_user(&st, &username).await?;
    if target.id == u.id {
        return Err(AppError::BadRequest("para apagar a própria conta use DELETE /me"));
    }
    if !u.role.can_manage(target.role) {
        return Err(AppError::Forbidden);
    }
    remove_user(&st, target.id, target.role).await?;
    audit::record(&st, Some(&u), "user_delete", &target.username, target.role.as_str()).await;
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

// ---------- auditoria ----------

#[derive(Deserialize)]
struct LogsQuery {
    action: Option<String>,
    actor: Option<String>,
    /// Id da última entrada da página anterior; devolve só as mais antigas.
    before: Option<i64>,
    limit: Option<i64>,
}

async fn list_logs(
    State(st): State<AppState>,
    Auth(u): Auth,
    Query(q): Query<LogsQuery>,
) -> AppResult<Json<Vec<AuditEntry>>> {
    if !u.role.can_invite_accounts() {
        return Err(AppError::Forbidden);
    }
    let rows: Vec<(i64, i64, String, String, String, String)> = sqlx::query_as(
        "SELECT id, ts, actor_name, action, target, detail FROM audit_log          WHERE ($1::text IS NULL OR action = $1)            AND ($2::text IS NULL OR lower(actor_name) = lower($2) OR lower(target) = lower($2))            AND ($3::bigint IS NULL OR id < $3)          ORDER BY id DESC LIMIT $4",
    )
    .bind(q.action.filter(|s| !s.is_empty()))
    .bind(q.actor.filter(|s| !s.is_empty()))
    .bind(q.before)
    .bind(q.limit.unwrap_or(50).clamp(1, 200))
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, ts, actor_name, action, target, detail)| AuditEntry { id, ts, actor_name, action, target, detail })
            .collect(),
    ))
}

// ---------- painel admin ----------

fn require_staff(u: &User) -> AppResult<()> {
    if u.role.can_invite_accounts() { Ok(()) } else { Err(AppError::Forbidden) }
}

async fn admin_overview(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Overview>> {
    require_staff(&u)?;
    let (users, guilds, channels, messages): (i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM guilds),                 (SELECT count(*) FROM channels), (SELECT count(*) FROM messages)",
    )
    .fetch_one(&st.db)
    .await?;
    Ok(Json(Overview { users, guilds, channels, messages, online: st.presence.online_ids().len() as i64 }))
}

async fn admin_guilds(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<AdminGuild>>> {
    require_staff(&u)?;
    let rows: Vec<(i64, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT g.id, g.name, o.username, (SELECT count(*) FROM guild_members m WHERE m.guild_id = g.id)          FROM guilds g LEFT JOIN users o ON o.id = g.owner_id ORDER BY g.id",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, owner, members)| AdminGuild {
                id,
                name,
                owner_name: owner.unwrap_or_else(|| "removido".into()),
                members,
            })
            .collect(),
    ))
}

/// Só o dono do Novinho apaga servidores (canais, mensagens e convites vão junto).
async fn admin_delete_guild(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Health>> {
    if u.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    let name: Option<(String,)> = sqlx::query_as("DELETE FROM guilds WHERE id = $1 RETURNING name")
        .bind(gid)
        .fetch_optional(&st.db)
        .await?;
    let Some((name,)) = name else { return Err(AppError::NotFound) };
    audit::record(&st, Some(&u), "guild_delete", &name, &gid.to_string()).await;
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

async fn admin_invites(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<AdminInvite>>> {
    require_staff(&u)?;
    let rows: Vec<(String, Option<String>, i32, i64)> = sqlx::query_as(
        "SELECT i.code, c.username, i.uses_left, i.created_at FROM invites i          LEFT JOIN users c ON c.id = i.created_by          WHERE i.kind = 'account' AND i.uses_left > 0 ORDER BY i.created_at DESC",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(code, by, uses_left, created_at)| AdminInvite {
                code,
                created_by_name: by.unwrap_or_else(|| "removido".into()),
                uses_left,
                created_at,
            })
            .collect(),
    ))
}

async fn admin_revoke_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(code): Path<String>,
) -> AppResult<Json<Health>> {
    require_staff(&u)?;
    let r = sqlx::query("DELETE FROM invites WHERE code = $1 AND kind = 'account' AND uses_left > 0")
        .bind(&code)
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    audit::record(&st, Some(&u), "invite_revoke", &code, "").await;
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

// ---------- invites ----------

/// Validade padrão de um convite de servidor.
const INVITE_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Nome e nº de membros do servidor de um convite ainda válido.
async fn invite_info(st: &AppState, code: &str) -> AppResult<Option<(String, String, i64)>> {
    Ok(sqlx::query_as(
        "SELECT i.kind, COALESCE(g.name, ''), \
                COALESCE((SELECT count(*) FROM guild_members m WHERE m.guild_id = g.id), 0) \
         FROM invites i LEFT JOIN guilds g ON g.id = i.guild_id \
         WHERE i.code = $1 AND i.uses_left > 0 \
           AND (i.expires_at IS NULL OR i.expires_at > $2)",
    )
    .bind(code)
    .bind(now_ms())
    .fetch_optional(&st.db)
    .await?)
}

/// Público (sem login): o app mostra isto no modal "Aceitar convite".
async fn invite_preview(
    State(st): State<AppState>,
    Path(code): Path<String>,
) -> AppResult<Json<InvitePreview>> {
    match invite_info(&st, &code).await? {
        Some((kind, guild_name, members)) => Ok(Json(InvitePreview { kind, guild_name, members })),
        None => Err(AppError::NotFound),
    }
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

fn html_page(body: &str) -> Html<String> {
    Html(format!(
        "<!doctype html><html lang=\"pt-BR\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Novinho</title>\
         <style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#313338;color:#dbdee1;\
         font-family:system-ui,sans-serif}}main{{background:#2b2d31;border-radius:8px;padding:32px;max-width:380px;\
         text-align:center}}h1{{color:#f2f3f5;margin:0 0 8px;font-size:22px}}p{{color:#949ba4}}\
         a.b{{display:inline-block;margin-top:16px;padding:10px 20px;border-radius:4px;background:#5865f2;\
         color:#fff;text-decoration:none;font-weight:600}}a.l{{display:block;margin-top:14px;color:#949ba4}}\
         </style></head><body><main>{body}</main></body></html>"
    ))
}

/// Página do link de convite (https://host/invite/{código}).
async fn invite_page(
    State(st): State<AppState>,
    Path(code): Path<String>,
) -> AppResult<(StatusCode, Html<String>)> {
    let safe_code = esc(&code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
    Ok(match invite_info(&st, &code).await? {
        Some((kind, name, members)) => {
            let (intro, title, extra, button) = if kind == "account" {
                ("Você foi convidado para o", "Novinho".to_string(), String::new(), "Criar minha conta")
            } else {
                ("Você foi convidado para", esc(&name), format!("<p>{members} membro(s)</p>"), "Abrir no Novinho")
            };
            (
                StatusCode::OK,
                html_page(&format!(
                    "<p>{intro}</p><h1>{title}</h1>{extra}\
                     <a class=\"b\" href=\"novinho://invite/{safe_code}\">{button}</a>\
                     <a class=\"l\" href=\"/download\">Ainda não tem o app? Baixar</a>",
                )),
            )
        }
        None => (
            StatusCode::NOT_FOUND,
            html_page("<h1>Convite inválido</h1><p>Este convite expirou, acabou os usos ou não existe.</p>"),
        ),
    })
}

async fn download_page() -> Html<String> {
    html_page("<h1>Novinho</h1><p>O download do app estará disponível aqui em breve.</p>")
}

/// Sai do servidor. O dono não pode sair (só apagar, pelo painel).
async fn leave_guild(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<StatusCode> {
    require_member(&st, gid, u.id).await?;
    let (name, owner): (String, Id) = sqlx::query_as("SELECT name, owner_id FROM guilds WHERE id = $1")
        .bind(gid)
        .fetch_one(&st.db)
        .await?;
    if owner == u.id {
        return Err(AppError::Conflict("o dono não pode sair do próprio servidor"));
    }
    sqlx::query("DELETE FROM guild_members WHERE guild_id = $1 AND user_id = $2")
        .bind(gid)
        .bind(u.id)
        .execute(&st.db)
        .await?;
    audit::record(&st, Some(&u), "guild_leave", &name, "").await;
    Ok(StatusCode::NO_CONTENT)
}

async fn insert_invite(
    st: &AppState,
    kind: &str,
    guild_id: Option<Id>,
    creator: &User,
    uses: Option<i32>,
) -> AppResult<Json<InviteResp>> {
    let code: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(10)
        .map(char::from)
        .collect();
    let now = now_ms();
    let expires_at: Option<i64> = (kind == "guild").then_some(now + INVITE_TTL_MS);
    sqlx::query(
        "INSERT INTO invites (code, guild_id, created_by, uses_left, created_at, kind, expires_at) \
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(&code)
    .bind(guild_id)
    .bind(creator.id)
    .bind(uses.unwrap_or(1).clamp(1, 100))
    .bind(now)
    .bind(kind)
    .bind(expires_at)
    .execute(&st.db)
    .await?;
    audit::record(st, Some(creator), "invite_create", &code, kind).await;
    Ok(Json(InviteResp { code }))
}

/// Convite para CRIAR conta: dono ou admin do Novinho.
async fn create_account_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<CreateInviteReq>,
) -> AppResult<Json<InviteResp>> {
    if !u.role.can_invite_accounts() {
        return Err(AppError::Forbidden);
    }
    insert_invite(&st, "account", None, &u, req.uses).await
}

/// Convite para entrar num servidor: qualquer membro; quem usa já precisa ter conta.
async fn create_guild_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
    Json(req): Json<CreateInviteReq>,
) -> AppResult<Json<InviteResp>> {
    require_member(&st, gid, u.id).await?;
    insert_invite(&st, "guild", Some(gid), &u, req.uses).await
}

/// Define o cargo de alguém (dono, admin ou membro). Só o dono; vale também para
/// rebaixar a si mesmo, desde que reste outro dono.
async fn set_role(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
    Json(req): Json<SetRoleReq>,
) -> AppResult<Json<User>> {
    if u.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    let mut target = find_user(&st, &username).await?;
    if target.role == Role::Owner && req.role != Role::Owner {
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE role = 'owner'")
            .fetch_one(&st.db)
            .await?;
        if n <= 1 {
            return Err(AppError::Conflict("precisa existir pelo menos um dono"));
        }
    }
    sqlx::query("UPDATE users SET role = $2 WHERE id = $1")
        .bind(target.id)
        .bind(req.role.as_str())
        .execute(&st.db)
        .await?;
    target.role = req.role;
    audit::record(&st, Some(&u), "role_change", &target.username, req.role.as_str()).await;
    Ok(Json(target))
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
         WHERE code = $1 AND uses_left > 0 AND kind = 'guild' \
           AND (expires_at IS NULL OR expires_at > $2) RETURNING guild_id",
    )
    .bind(&code)
    .bind(now_ms())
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
    audit::record(&st, Some(&u), "invite_use", &code, "convite de servidor").await;
    if res.rows_affected() > 0 {
        audit::record(&st, Some(&u), "guild_join", &g.1, "").await;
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
    for (pos, (cat_name, ch_name, kind)) in
        [("Canais de texto", "geral", "text"), ("Canais de voz", "Voz", "voice")].into_iter().enumerate()
    {
        let cat_id = st.ids.next();
        sqlx::query("INSERT INTO categories (id, guild_id, name, position, created_at) VALUES ($1,$2,$3,$4,$5)")
            .bind(cat_id)
            .bind(gid)
            .bind(cat_name)
            .bind(pos as i32)
            .bind(now)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO channels (id, guild_id, name, kind, category_id, created_at) VALUES ($1,$2,$3,$4,$5,$6)",
        )
        .bind(st.ids.next())
        .bind(gid)
        .bind(ch_name)
        .bind(kind)
        .bind(cat_id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    audit::record(&st, Some(&u), "guild_create", req.name.trim(), "").await;
    Ok(Json(Guild { id: gid, name: req.name.trim().to_string(), owner_id: u.id }))
}

async fn list_channels(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Vec<Channel>>> {
    require_member(&st, gid, u.id).await?;
    let rows: Vec<(i64, String, String, Option<i64>, i32)> = sqlx::query_as(
        "SELECT id, name, kind, category_id, position FROM channels WHERE guild_id = $1 ORDER BY position, id",
    )
    .bind(gid)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .filter_map(|(id, name, kind, category_id, position)| {
                ChannelKind::parse(&kind)
                    .map(|kind| Channel { id, guild_id: gid, name, kind, category_id, position })
            })
            .collect(),
    ))
}

async fn list_categories(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Vec<Category>>> {
    require_member(&st, gid, u.id).await?;
    let rows: Vec<(i64, String, i32)> =
        sqlx::query_as("SELECT id, name, position FROM categories WHERE guild_id = $1 ORDER BY position, id")
            .bind(gid)
            .fetch_all(&st.db)
            .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, position)| Category { id, guild_id: gid, name, position })
            .collect(),
    ))
}

async fn create_category(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
    Json(req): Json<CreateCategoryReq>,
) -> AppResult<Json<Category>> {
    require_admin(&st, gid, u.id).await?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let (position,): (i32,) =
        sqlx::query_as("SELECT COALESCE(max(position) + 1, 0) FROM categories WHERE guild_id = $1")
            .bind(gid)
            .fetch_one(&st.db)
            .await?;
    let cat = Category { id: st.ids.next(), guild_id: gid, name: req.name.trim().to_string(), position };
    sqlx::query("INSERT INTO categories (id, guild_id, name, position, created_at) VALUES ($1,$2,$3,$4,$5)")
        .bind(cat.id)
        .bind(gid)
        .bind(&cat.name)
        .bind(cat.position)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    st.publish(gid, None, &Event::CategoryCreate(cat.clone()));
    Ok(Json(cat))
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
    if let Some(cid) = req.category_id {
        let ok: Option<(i64,)> = sqlx::query_as("SELECT id FROM categories WHERE id = $1 AND guild_id = $2")
            .bind(cid)
            .bind(gid)
            .fetch_optional(&st.db)
            .await?;
        if ok.is_none() {
            return Err(AppError::BadRequest("categoria inválida"));
        }
    }
    let (position,): (i32,) = sqlx::query_as(
        "SELECT COALESCE(max(position) + 1, 0) FROM channels WHERE guild_id = $1 AND category_id IS NOT DISTINCT FROM $2",
    )
    .bind(gid)
    .bind(req.category_id)
    .fetch_one(&st.db)
    .await?;
    let ch = Channel {
        id: st.ids.next(),
        guild_id: gid,
        name: req.name.trim().to_string(),
        kind: req.kind,
        category_id: req.category_id,
        position,
    };
    sqlx::query(
        "INSERT INTO channels (id, guild_id, name, kind, category_id, position, created_at) VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
        .bind(ch.id)
        .bind(gid)
        .bind(&ch.name)
        .bind(ch.kind.as_str())
        .bind(ch.category_id)
        .bind(ch.position)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    audit::record(&st, Some(&u), "channel_create", &ch.name, &gid.to_string()).await;
    st.publish(gid, None, &Event::ChannelCreate(ch.clone()));
    Ok(Json(ch))
}

async fn list_members(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Vec<MemberInfo>>> {
    require_member(&st, gid, u.id).await?;
    let rows: Vec<(i64, String, String, String)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.role FROM users u          JOIN guild_members m ON m.user_id = u.id WHERE m.guild_id = $1 ORDER BY u.id",
    )
    .bind(gid)
    .fetch_all(&st.db)
    .await?;
    let online = st.presence.online_ids();
    Ok(Json(
        rows.into_iter()
            .map(|(id, username, display_name, role)| MemberInfo {
                online: online.contains(&id),
                user: User { id, username, display_name, role: Role::parse(&role), avatar: None },
            })
            .collect(),
    ))
}

async fn voice_states(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Vec<VoiceState>>> {
    require_member(&st, gid, u.id).await?;
    let chans: Vec<(i64,)> = sqlx::query_as("SELECT id FROM channels WHERE guild_id = $1 AND kind = 'voice'")
        .bind(gid)
        .fetch_all(&st.db)
        .await?;
    let chans: Vec<Id> = chans.into_iter().map(|(c,)| c).collect();
    let pairs = st.presence.voice_in(&chans);
    let uids: Vec<i64> = pairs.iter().map(|(_, u)| *u).collect();
    let rows: Vec<(i64, String, String, String)> =
        sqlx::query_as("SELECT id, username, display_name, role FROM users WHERE id = ANY($1)")
            .bind(&uids)
            .fetch_all(&st.db)
            .await?;
    let users: std::collections::HashMap<i64, User> = rows
        .into_iter()
        .map(|(id, username, display_name, role)| {
            (id, User { id, username, display_name, role: Role::parse(&role), avatar: None })
        })
        .collect();
    Ok(Json(
        pairs
            .into_iter()
            .filter_map(|(channel_id, uid)| users.get(&uid).map(|user| VoiceState { channel_id, user: user.clone() }))
            .collect(),
    ))
}

async fn guild_of_channel(st: &AppState, cid: Id) -> AppResult<Option<(Id, String)>> {
    Ok(sqlx::query_as("SELECT guild_id, kind FROM channels WHERE id = $1")
        .bind(cid)
        .fetch_optional(&st.db)
        .await?)
}

/// Informa em qual canal de voz o usuário está (ou `null` ao sair). A mídia em si vai pelo LiveKit.
async fn set_voice_state(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<VoiceStateReq>,
) -> AppResult<StatusCode> {
    let mut new_guild = None;
    if let Some(cid) = req.channel_id {
        let Some((gid, kind)) = guild_of_channel(&st, cid).await? else {
            return Err(AppError::NotFound);
        };
        require_member(&st, gid, u.id).await?;
        if kind != "voice" {
            return Err(AppError::BadRequest("canal não é de voz"));
        }
        new_guild = Some(gid);
    }
    let prev = st.presence.set_voice(u.id, req.channel_id);
    if let Some(p) = prev {
        if let Some((pg, _)) = guild_of_channel(&st, p).await? {
            if Some(pg) != new_guild {
                st.publish(pg, None, &Event::VoiceUpdate { guild_id: pg, channel_id: None, user: u.clone() });
            }
        }
    }
    if let (Some(gid), Some(cid)) = (new_guild, req.channel_id) {
        st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: Some(cid), user: u });
    }
    Ok(StatusCode::NO_CONTENT)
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
    // LEFT JOIN: mensagens de contas removidas continuam, com autor "removido".
    let rows: Vec<(i64, Option<i64>, String, i64, Option<String>, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT m.id, m.author_id, m.content, m.created_at, u.username, u.display_name, u.role \
         FROM messages m LEFT JOIN users u ON u.id = m.author_id \
         WHERE m.channel_id = $1 AND m.id < $2 ORDER BY m.id DESC LIMIT $3",
    )
    .bind(cid)
    .bind(q.before.unwrap_or(i64::MAX))
    .bind(limit)
    .fetch_all(&st.db)
    .await?;
    let mut out: Vec<Message> = rows
        .into_iter()
        .map(|(id, aid, content, created_at, username, display_name, role)| Message {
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
