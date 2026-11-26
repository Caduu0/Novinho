use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::{Html, IntoResponse},
    routing::{get, post, put},
    Json, Router,
};
use novinho_proto::*;
use std::collections::HashSet;
use rand::{distributions::Alphanumeric, Rng};
use serde::Deserialize;

use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::{self, Auth};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .merge(crate::extras::router())
        .merge(crate::notify::router())
        .merge(crate::site::router())

        .route("/auth/register", post(register))
        .route("/auth/login", post(login))
        .route("/auth/config", get(auth_config))
        .route("/auth/forgot", post(forgot))
        .route("/auth/reset", post(reset_password))
        .route("/reset/{token}", get(reset_page))
        .route("/me/email", get(my_email))
        // Convites de CONTA: só admins do Novinho.
        .route("/admin/invites", get(admin_invites).post(create_account_invite))
        .route("/admin/logs", get(list_logs))
        .route("/admin/improvements", get(list_improvements).post(add_improvement))
        .route("/admin/improvements/close", post(close_improvements))
        .route("/admin/improvements/{id}/reopen", post(reopen_improvement))
        .route("/admin/improvements/{id}/files", post(add_improvement_file).layer(axum::extract::DefaultBodyLimit::max(7 * 1024 * 1024)))
        .route("/admin/improvements/{id}/files/{fid}", axum::routing::delete(delete_improvement_file))
        .route("/admin/improvement-files/{fid}", get(get_improvement_file))
        .route("/admin/improvements/{id}", axum::routing::delete(delete_improvement).put(update_improvement))
        .route("/admin/overview", get(admin_overview))
        .route("/admin/invites/{code}", axum::routing::delete(admin_revoke_invite))
        .route("/admin/users", get(list_users))
        .route("/admin/users/{username}", axum::routing::delete(delete_user).patch(admin_update_user))
        .route("/admin/users/{username}/role", put(set_role))
        .route("/admin/users/{username}/disabled", put(set_disabled))
        .route("/admin/users/{username}/roles/{role_id}", put(assign_role).delete(unassign_role))
        .route("/admin/roles", get(list_roles).post(create_role))
        .route("/admin/roles/{id}", axum::routing::patch(update_role).delete(delete_role))
        .route("/me/permissions", get(my_perms))
        .route("/channels/{id}", axum::routing::patch(update_channel).delete(delete_channel))
        // Cada um gerencia a si mesmo.
        .route("/me", get(me).patch(update_me))
        .route("/me/password", put(change_password))
        .route("/invites/{code}/preview", get(invite_preview))
        .route("/invite/{code}", get(invite_page))
        .route("/download", get(download_page))
        .route("/logo.svg", get(logo_svg))
        .route("/favicon.svg", get(logo_svg))
        .route("/logo.png", get(logo_png))
        .route("/guilds", get(list_guilds))
        .route("/guilds/{id}", axum::routing::patch(rename_guild))
        .route("/guilds/{id}/channels", get(list_channels).post(create_channel))
        .route("/guilds/{id}/members", get(list_members))
        .route("/guilds/{id}/voice-states", get(voice_states))
        .route("/voice/state", put(set_voice_state))
        .route("/voice/move", post(voice_move))
        .route("/voice/mute", post(voice_mute))
        .route("/channels/{id}/move", put(move_channel))
        .route("/roles/base", get(base_roles))
        .route("/categories/{id}", axum::routing::delete(delete_category).patch(update_category))

        .route("/categories/{id}/move", put(move_category))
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

/// Permissões efetivas: as do cargo base mais as dos cargos personalizados. É sempre o servidor
/// quem decide; o app só esconde botões.
/// Permissões do cargo base (o dono pode ter editado as do admin e do membro).
async fn base_perm_set(st: &AppState, role: Role) -> AppResult<HashSet<Perm>> {
    if role == Role::Owner {
        return Ok(Perm::ALL.into_iter().collect());
    }
    let r: Option<(Option<Vec<String>>,)> = sqlx::query_as("SELECT perms FROM base_roles WHERE role = $1")
        .bind(role.as_str())
        .fetch_optional(&st.db)
        .await?;
    Ok(match r {
        Some((Some(list),)) => list.iter().filter_map(|p| Perm::parse(p)).collect(),
        _ => Perm::base(role).into_iter().collect(),
    })
}

pub(crate) async fn perms_of(st: &AppState, u: &User) -> AppResult<HashSet<Perm>> {
    let mut set: HashSet<Perm> = base_perm_set(st, u.role).await?;
    let rows: Vec<(Vec<String>,)> = sqlx::query_as(
        "SELECT r.perms FROM roles r JOIN user_roles ur ON ur.role_id = r.id WHERE ur.user_id = $1",
    )
    .bind(u.id)
    .fetch_all(&st.db)
    .await?;
    for (ps,) in rows {
        set.extend(ps.iter().filter_map(|p| Perm::parse(p)));
    }
    Ok(set)
}

pub(crate) async fn require(st: &AppState, u: &User, p: Perm) -> AppResult<()> {
    if perms_of(st, u).await?.contains(&p) { Ok(()) } else { Err(AppError::Forbidden) }
}

/// Quem tem qualquer permissão administrativa pode ver contas e cargos (precisa deles para agir).
/// Painel aberto + uma das abas liberada para o cargo (0 Visão geral … 6 Melhorias).
/// Basta ter uma das abas listadas.
async fn require_tab(st: &AppState, u: &User, tabs: &[usize]) -> AppResult<()> {
    let perms = perms_of(st, u).await?;
    let ok = perms.contains(&Perm::AdminPanel) && tabs.iter().any(|t| Perm::tab(*t).map(|t| perms.contains(&t)).unwrap_or(false));
    if ok { Ok(()) } else { Err(AppError::Forbidden) }
}

async fn require_any_admin(st: &AppState, u: &User) -> AppResult<()> {
    // permissões "de uso" (apagar mensagens, banner animado) não dão acesso a contas e cargos
    let use_only = |p: Perm| matches!(p, Perm::ManageMessages | Perm::AnimatedBanner | Perm::CustomBackground) || p.is_tab();
    let admin = perms_of(st, u).await?.into_iter().any(|p| !use_only(p));

    if admin { Ok(()) } else { Err(AppError::Forbidden) }
}

/// `actor` pode mexer na conta `target`? Dono: qualquer uma. Os demais: só membros comuns que
/// não tenham mais poder que eles (evita tomar a conta de alguém mais forte).
async fn can_act_on(st: &AppState, actor: &User, target: &User) -> AppResult<bool> {
    if actor.role == Role::Owner {
        return Ok(true);
    }
    if target.role != Role::Member {
        return Ok(false);
    }
    let mine = perms_of(st, actor).await?;
    let theirs = perms_of(st, target).await?;
    Ok(theirs.is_subset(&mine))
}

fn valid_username(s: &str) -> bool {
    (2..=32).contains(&s.chars().count())
        && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

fn valid_name(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().count() <= 64
}

/// E-mail em minúsculas, ou `None` se não parece um endereço.
fn normalize_email(s: &str) -> Option<String> {
    let t = s.trim().to_lowercase();
    let (local, domain) = t.split_once('@')?;
    let bad = |c: char| c.is_whitespace() || c.is_control() || "<>,;\"'()\\@".contains(c);
    if t.len() > 254
        || local.is_empty()
        || local.len() > 64
        || domain.len() < 3
        || !domain.contains('.')
        || domain.starts_with('.')
        || domain.ends_with('.')
        || t.chars().any(|c| c != '@' && bad(c))
        || domain.contains('@')
    {
        return None;
    }
    Some(t)
}

fn unique_conflict(e: &dyn sqlx::error::DatabaseError) -> AppError {
    match e.constraint() {
        Some(c) if c.contains("email") => AppError::Conflict("e-mail já cadastrado"),
        _ => AppError::Conflict("usuário já existe"),
    }
}

// ---------- auth ----------

/// Público: o app só mostra "Enviar por e-mail" e "Esqueci a senha" se o servidor tem SMTP.
async fn auth_config(State(st): State<AppState>) -> Json<AuthConfig> {
    Json(AuthConfig { smtp: st.mailer.is_some() })
}

/// Pede link de redefinição. A resposta é sempre a mesma, exista ou não a conta.
async fn forgot(State(st): State<AppState>, Json(req): Json<ForgotReq>) -> AppResult<Json<Health>> {
    let Some(mailer) = st.mailer.clone() else {
        return Err(AppError::Unavailable("recuperação por e-mail indisponível neste servidor"));
    };
    if let Some(email) = normalize_email(&req.email) {
        let row: Option<(Id, String)> =
            sqlx::query_as("SELECT id, username FROM users WHERE lower(email) = $1")
                .bind(&email)
                .fetch_optional(&st.db)
                .await?;
        if let Some((uid, uname)) = row {
            let now = now_ms();
            let recent: Option<(i32,)> =
                sqlx::query_as("SELECT 1 FROM password_resets WHERE user_id = $1 AND created_at > $2")
                    .bind(uid)
                    .bind(now - 60_000)
                    .fetch_optional(&st.db)
                    .await?;
            if recent.is_none() {
                let token = auth::new_token();
                let mut tx = st.db.begin().await?;
                sqlx::query("DELETE FROM password_resets WHERE user_id = $1").bind(uid).execute(&mut *tx).await?;
                sqlx::query("INSERT INTO password_resets (token_hash, user_id, created_at, expires_at) VALUES ($1,$2,$3,$4)")
                    .bind(auth::token_hash(&token))
                    .bind(uid)
                    .bind(now)
                    .bind(now + 60 * 60 * 1000)
                    .execute(&mut *tx)
                    .await?;
                tx.commit().await?;
                let body = format!(
                    "Olá, {uname}!\n\nRecebemos um pedido para redefinir a senha da sua conta no Novinho.\n\
                     Abra o link (vale por 1 hora e só funciona uma vez):\n{}/reset/{token}\n\n\
                     Se não foi você, ignore este e-mail.",
                    st.public_url
                );
                let link = format!("{}/reset/{token}", st.public_url);
                let html = email_html(
                    &st.public_url,
                    &format!("Redefinir a senha de {}", esc(&uname)),
                    "Recebemos um pedido para redefinir a senha da sua conta no Novinho.",
                    "Criar nova senha",
                    &link,
                    "O link vale por 1 hora e só funciona uma vez. Se não foi você quem pediu, ignore este e-mail: sua senha continua a mesma.",
                );
                // Em segundo plano, para a resposta não revelar se a conta existe.
                tokio::spawn(async move {
                    if let Err(e) = mailer.send_html(&email, "Redefinir senha do Novinho", body, html).await {
                        eprintln!("falha ao enviar e-mail de redefinição: {e}");
                    }
                });
                audit::record(&st, None, "password_reset_request", &uname, "").await;
            }
        }
    }
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

async fn reset_password(State(st): State<AppState>, Json(req): Json<ResetReq>) -> AppResult<Json<Health>> {
    if req.password.chars().count() < 8 || req.password.len() > 256 {
        return Err(AppError::BadRequest("senha deve ter de 8 a 256 caracteres"));
    }
    let hash = auth::hash_password(req.password).await?;
    let mut tx = st.db.begin().await?;
    let row: Option<(Id,)> =
        sqlx::query_as("DELETE FROM password_resets WHERE token_hash = $1 AND expires_at > $2 RETURNING user_id")
            .bind(auth::token_hash(&req.token))
            .bind(now_ms())
            .fetch_optional(&mut *tx)
            .await?;
    let Some((uid,)) = row else {
        return Err(AppError::BadRequest("link inválido ou expirado"));
    };
    let (uname,): (String,) = sqlx::query_as("UPDATE users SET password_hash = $2 WHERE id = $1 RETURNING username")
        .bind(uid)
        .bind(hash)
        .fetch_one(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(uid).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM password_resets WHERE user_id = $1").bind(uid).execute(&mut *tx).await?;
    tx.commit().await?;
    audit::record(&st, None, "password_reset", &uname, "por e-mail").await;
    crate::notify::account(&st, uid, "Sua senha foi redefinida", "A senha da sua conta foi redefinida pelo link enviado por e-mail. Se não foi você, fale com um administrador agora.").await;

    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

/// Página aberta pelo link do e-mail (define a nova senha).
async fn reset_page(Path(token): Path<String>) -> Html<String> {
    let t = esc(&token.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
    let inp = "style=\"display:block;width:100%;box-sizing:border-box;margin:14px 0 0;padding:10px;border-radius:4px;\
               border:0;background:#1e1f22;color:#dbdee1;font-size:15px\"";
    let btn = "style=\"margin-top:14px;padding:10px 20px;border:0;border-radius:4px;background:#5865f2;color:#fff;\
               font-weight:600;font-size:15px;cursor:pointer\"";
    html_page(&format!(
        "<h1>Nova senha</h1><p>Escolha uma senha nova (mínimo 8 caracteres).</p>\
         <form id=\"f\" data-t=\"{t}\"><input {inp} type=\"password\" id=\"p\" minlength=\"8\" \
         placeholder=\"Nova senha\" required><button {btn}>Salvar</button></form><p id=\"m\"></p>\
         <script>f.onsubmit=async e=>{{e.preventDefault();const r=await fetch('/auth/reset',{{method:'POST',\
         headers:{{'content-type':'application/json'}},body:JSON.stringify({{token:f.dataset.t,password:p.value}})}});\
         if(r.ok){{m.textContent='Senha alterada! Já pode entrar no Novinho.';f.remove()}}\
         else{{m.textContent=(await r.json()).error||'Erro'}}}}</script>"
    ))
}

async fn register(
    State(st): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> AppResult<Json<AuthResp>> {
    if !valid_username(&req.username) {
        return Err(AppError::BadRequest("usuário inválido (2-32, letras/números/_/.)"));
    }
    let Some(email) = normalize_email(&req.email) else {
        return Err(AppError::BadRequest("e-mail inválido"));
    };
    if req.password.chars().count() < 8 || req.password.len() > 256 {
        return Err(AppError::BadRequest("senha deve ter de 8 a 256 caracteres"));
    }
    if req.invite.trim().is_empty() {
        return Err(AppError::BadRequest("convite inválido"));
    }
    let hash = auth::hash_password(req.password).await?;
    let id = st.ids.next();
    let mut tx = st.db.begin().await?;

    // Só convite de conta (emitido por admin) cria conta. Convite único (com e-mail)
    // só vale para aquele e-mail e expira; o universal não expira e tem N usos.
    let inv: Option<(Option<String>,)> = sqlx::query_as(
        "UPDATE invites SET uses_left = uses_left - 1 \
         WHERE code = $1 AND uses_left > 0 \
           AND (expires_at IS NULL OR expires_at > $2) RETURNING email",
    )
    .bind(&req.invite)
    .bind(now_ms())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((inv_email,)) = inv else {
        return Err(AppError::BadRequest("convite inválido, expirado ou esgotado"));
    };
    if let Some(ie) = inv_email {
        if ie.to_lowercase() != email {
            // Sai sem commit: o uso do convite volta.
            return Err(AppError::BadRequest("este convite é para outro e-mail"));
        }
    }

    // O primeiro usuário do sistema (convite inicial) vira DONO; os demais, membros.
    let ins = sqlx::query(
        "INSERT INTO users (id, username, display_name, password_hash, created_at, role, email) \
         VALUES ($1, $2, $2, $3, $4, \
                 CASE WHEN NOT EXISTS (SELECT 1 FROM users) THEN 'owner' ELSE 'member' END, $5)",
    )
    .bind(id)
    .bind(&req.username)
    .bind(&hash)
    .bind(now_ms())
    .bind(&email)
    .execute(&mut *tx)
    .await;
    if let Err(sqlx::Error::Database(e)) = &ins {
        if e.is_unique_violation() {
            return Err(unique_conflict(e.as_ref()));
        }
    }
    ins?;
    let (role,): (String,) = sqlx::query_as("SELECT role FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    // Servidor único: o 1º cadastro (o dono) o cria; todo mundo entra nele ao se cadastrar.
    let existing: Option<(i64,)> = sqlx::query_as("SELECT id FROM guilds LIMIT 1").fetch_optional(&mut *tx).await?;
    let gid = match existing {
        Some((g,)) => g,
        None => create_default_guild(&st, &mut tx, id).await?,
    };
    sqlx::query("INSERT INTO guild_members (guild_id, user_id, joined_at) VALUES ($1,$2,$3)")
        .bind(gid)
        .bind(id)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    let user = User {
        id,
        username: req.username.clone(),
        display_name: req.username,
        role: Role::parse(&role),
        avatar: None,
    };
    let token = auth::create_session(&st, id, req.remember).await?;
    st.publish(gid, Some(id), &Event::MemberJoin { guild_id: gid, user: user.clone() });
    audit::record(&st, Some(&user), "invite_use", &req.invite, "convite de conta").await;
    audit::record(&st, Some(&user), "register", &user.username, user.role.as_str()).await;
    Ok(Json(AuthResp { token, user }))
}

async fn login(
    State(st): State<AppState>,
    Json(req): Json<LoginReq>,
) -> AppResult<Json<AuthResp>> {
    let row: Option<(i64, String, String, String, String, bool)> = sqlx::query_as(
        "SELECT id, username, display_name, role, password_hash, disabled FROM users WHERE lower(username) = lower($1) OR lower(email) = lower($1) ORDER BY (lower(username) = lower($1)) DESC LIMIT 1",
    )
    .bind(req.username.trim())
    .fetch_optional(&st.db)
    .await?;
    let Some((id, username, display_name, role, hash, disabled)) = row else {
        audit::record(&st, None, "login_fail", &req.username, "usuário inexistente").await;
        return Err(AppError::Unauthorized);
    };
    if !auth::verify_password(req.password, hash).await {
        audit::record(&st, None, "login_fail", &req.username, "senha incorreta").await;
        return Err(AppError::Unauthorized);
    }
    if disabled {
        audit::record(&st, None, "login_fail", &username, "conta desativada").await;
        return Err(AppError::Conflict("conta desativada, fale com um administrador"));
    }
    let token = auth::create_session(&st, id, req.remember).await?;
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
    let old_name = u.display_name.clone();
    u.display_name = req.display_name.trim().to_string();
    sqlx::query("UPDATE users SET display_name = $2 WHERE id = $1")
        .bind(u.id)
        .bind(&u.display_name)
        .execute(&st.db)
        .await?;
    if let Some(d) = audit::changed("Nome de exibição", &old_name, &u.display_name) {
        audit::record(&st, Some(&u), "me_update", &u.username, &d).await;
    }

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
    audit::record(&st, Some(&u), "password_change", &u.username, "").await;
    crate::notify::account(&st, u.id, "Sua senha foi alterada", "A senha da sua conta foi alterada. Se não foi você, use \"Esqueci a senha\" e fale com um administrador.").await;

    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

/// Apaga a conta. O histórico de mensagens fica (autor vira "removido").
async fn remove_user(st: &AppState, id: Id, role: Role) -> AppResult<()> {
    if role == Role::Owner {
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE role = 'owner'")
            .fetch_one(&st.db)
            .await?;
        if n <= 1 {
            return Err(AppError::Conflict("não dá para remover o único dono"));
        }
    }
    // Quem é dono (registrado) do servidor passa a posse para outro dono do Novinho.
    sqlx::query(
        "UPDATE guilds SET owner_id = (SELECT id FROM users WHERE role = 'owner' AND id <> $1 ORDER BY id LIMIT 1) \
         WHERE owner_id = $1",
    )
    .bind(id)
    .execute(&st.db)
    .await?;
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

/// Lista contas (com cargos e estado) para quem pode ver o painel.
async fn list_users(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<AdminUser>>> {
    require_any_admin(&st, &u).await?;
    let rows: Vec<(i64, String, String, String, Option<String>, bool, Vec<i64>)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.role, u.email, u.disabled, \
                COALESCE(array_agg(ur.role_id) FILTER (WHERE ur.role_id IS NOT NULL), '{}') \
         FROM users u LEFT JOIN user_roles ur ON ur.user_id = u.id GROUP BY u.id ORDER BY u.id",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, username, display_name, role, email, disabled, roles)| AdminUser {
                user: User { id, username, display_name, role: Role::parse(&role), avatar: None },
                email,
                roles,
                disabled,
            })
            .collect(),
    ))
}

async fn admin_user_by_id(st: &AppState, id: Id) -> AppResult<AdminUser> {
    let row: (i64, String, String, String, Option<String>, bool, Vec<i64>) = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.role, u.email, u.disabled, \
                COALESCE(array_agg(ur.role_id) FILTER (WHERE ur.role_id IS NOT NULL), '{}') \
         FROM users u LEFT JOIN user_roles ur ON ur.user_id = u.id WHERE u.id = $1 GROUP BY u.id",
    )
    .bind(id)
    .fetch_one(&st.db)
    .await?;
    Ok(AdminUser {
        user: User { id: row.0, username: row.1, display_name: row.2, role: Role::parse(&row.3), avatar: None },
        email: row.4,
        roles: row.6,
        disabled: row.5,
    })
}

async fn my_email(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<EmailResp>> {
    let (email,): (Option<String>,) = sqlx::query_as("SELECT email FROM users WHERE id = $1")
        .bind(u.id)
        .fetch_one(&st.db)
        .await?;
    Ok(Json(EmailResp { email }))
}

/// Só o painel admin muda nome de usuário e e-mail. Dono: qualquer conta; admin: membros (e a si).
async fn admin_update_user(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
    Json(req): Json<AdminUpdateUserReq>,
) -> AppResult<Json<AdminUser>> {
    require(&st, &u, Perm::EditUsers).await?;
    let target = find_user(&st, &username).await?;
    if target.id != u.id && !can_act_on(&st, &u, &target).await? {
        return Err(AppError::Forbidden);
    }
    let new_name = match req.username.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(n) if valid_username(n) => Some(n.to_string()),
        Some(_) => return Err(AppError::BadRequest("usuário inválido (2-32, letras/números/_/.)")),
        None => None,
    };
    let new_email = match req.email.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => Some(normalize_email(e).ok_or(AppError::BadRequest("e-mail inválido"))?),
        None => None,
    };
    if new_name.is_none() && new_email.is_none() {
        return Err(AppError::BadRequest("nada para alterar"));
    }
    let before = admin_user_by_id(&st, target.id).await?;
    let old_address = crate::notify::address_of(&st, target.id).await;
    // O nome de exibição acompanha o usuário enquanto for igual a ele.

    let res = sqlx::query(
        "UPDATE users SET \
           display_name = CASE WHEN $2::text IS NOT NULL AND display_name = username THEN $2 ELSE display_name END, \
           username = COALESCE($2, username), email = COALESCE($3, email) WHERE id = $1",
    )
    .bind(target.id)
    .bind(&new_name)
    .bind(&new_email)
    .execute(&st.db)
    .await;
    if let Err(sqlx::Error::Database(e)) = &res {
        if e.is_unique_violation() {
            return Err(unique_conflict(e.as_ref()));
        }
    }
    res?;
    let out = admin_user_by_id(&st, target.id).await?;
    let (old_mail, new_mail) = (before.email.clone().unwrap_or_default(), out.email.clone().unwrap_or_default());
    let changes: Vec<String> = [
        audit::changed("Usuário", &before.user.username, &out.user.username),
        audit::changed("E-mail", &old_mail, &new_mail),
    ]
    .into_iter()
    .flatten()
    .collect();
    if !changes.is_empty() {
        let detail = format!(
            "{}\n\nANTES\nUsuário: {}\nE-mail: {old_mail}\n\nDEPOIS\nUsuário: {}\nE-mail: {new_mail}",
            changes.join(" · "),
            before.user.username,
            out.user.username
        );
        audit::record(&st, Some(&u), "user_update", &target.username, &detail).await;
        if target.id != u.id {
            let text = format!("Um administrador ({}) alterou a sua conta. {}", u.username, changes.join(". "));
            // trocou o e-mail: o endereço antigo também precisa saber
            if let Some(old) = old_address.filter(|o| !o.eq_ignore_ascii_case(&new_mail)) {
                crate::notify::send_to(&st, old, "Sua conta foi alterada", &text);
            }
            crate::notify::account(&st, target.id, "Sua conta foi alterada", &text).await;
        }
    }

    Ok(Json(out))
}

/// Remove a conta de outra pessoa. Dono: qualquer uma. Admin: só membros.
async fn delete_user(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
) -> AppResult<Json<Health>> {
    require(&st, &u, Perm::DeleteUsers).await?;
    let target = find_user(&st, &username).await?;
    if target.id == u.id {
        return Err(AppError::BadRequest("para apagar a própria conta use DELETE /me"));
    }
    if !can_act_on(&st, &u, &target).await? {
        return Err(AppError::Forbidden);
    }
    let before = admin_user_by_id(&st, target.id).await?;
    let address = crate::notify::address_of(&st, target.id).await;
    let role = base_role_name(&st, target.role).await;
    remove_user(&st, target.id, target.role).await?;
    let detail = format!(
        "Cargo: {role}\n\nANTES\nUsuário: {}\nNome: {}\nE-mail: {}\nCargo: {role}\nConta: {}",
        before.user.username,
        before.user.display_name,
        before.email.unwrap_or_default(),
        if before.disabled { "desativada" } else { "ativa" }
    );
    audit::record(&st, Some(&u), "user_delete", &target.username, &detail).await;
    if let Some(to) = address {
        crate::notify::send_to(&st, to, "Sua conta foi excluída", "Um administrador excluiu a sua conta do Novinho.");
    }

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
    require(&st, &u, Perm::ViewLogs).await?;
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

async fn admin_overview(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Overview>> {
    require_tab(&st, &u, &[0]).await?;
    let (users, channels, messages): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM channels), (SELECT count(*) FROM messages)",
    )
    .fetch_one(&st.db)
    .await?;
    let (invites,): (i64,) = sqlx::query_as("SELECT count(*) FROM invites WHERE uses_left > 0 AND (expires_at IS NULL OR expires_at > $1)")
        .bind(now_ms())
        .fetch_one(&st.db)
        .await?;
    Ok(Json(Overview { users, channels, messages, online: st.presence.online_ids().len() as i64, invites }))
}

async fn admin_invites(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<AdminInvite>>> {
    require_tab(&st, &u, &[2]).await?;
    let rows: Vec<(String, Option<String>, i32, i64, Option<String>, Option<i64>, Option<i32>)> = sqlx::query_as(
        "SELECT i.code, c.username, i.uses_left, i.created_at, i.email, i.expires_at, i.max_uses FROM invites i \
         LEFT JOIN users c ON c.id = i.created_by \
         WHERE i.uses_left > 0 AND (i.expires_at IS NULL OR i.expires_at > $1) \
         ORDER BY i.created_at DESC",
    )
    .bind(now_ms())
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(code, by, uses_left, created_at, email, expires_at, max_uses)| AdminInvite {
                max_uses: max_uses.unwrap_or(uses_left),
                code,
                created_by_name: by.unwrap_or_else(|| "removido".into()),
                uses_left,
                created_at,
                email,
                expires_at,
            })
            .collect(),
    ))
}

async fn admin_revoke_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(code): Path<String>,
) -> AppResult<Json<Health>> {
    require(&st, &u, Perm::RevokeInvites).await?;
    let r: Option<(i32, Option<i32>, Option<String>)> =
        sqlx::query_as("DELETE FROM invites WHERE code = $1 AND uses_left > 0 RETURNING uses_left, max_uses, email")
            .bind(&code)
            .fetch_optional(&st.db)
            .await?;
    let Some((left, max, email)) = r else { return Err(AppError::NotFound) };
    let para = email.unwrap_or_else(|| "qualquer pessoa".into());
    let detail = format!("Era para {para}\n\nANTES\nPara: {para}\nUsos restantes: {left} de {}", max.unwrap_or(left));
    audit::record(&st, Some(&u), "invite_revoke", &code, &detail).await;

    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

// ---------- invites ----------

/// Nome do servidor único (antes de existir o primeiro cadastro, "Novinho").
async fn server_name(st: &AppState) -> AppResult<String> {
    let r: Option<(String,)> = sqlx::query_as("SELECT name FROM guilds LIMIT 1").fetch_optional(&st.db).await?;
    Ok(r.map(|(n,)| n).unwrap_or_else(|| "Novinho".into()))
}

/// E-mail ao qual um convite ainda válido está preso (`Some(None)` = universal; `None` = inválido).
async fn invite_info(st: &AppState, code: &str) -> AppResult<Option<Option<String>>> {
    let r: Option<(Option<String>,)> = sqlx::query_as(
        "SELECT email FROM invites WHERE code = $1 AND uses_left > 0 AND (expires_at IS NULL OR expires_at > $2)",
    )
    .bind(code)
    .bind(now_ms())
    .fetch_optional(&st.db)
    .await?;
    Ok(r.map(|(e,)| e))
}

/// Público (sem login): o app mostra isto no modal "Aceitar convite".
async fn invite_preview(
    State(st): State<AppState>,
    Path(code): Path<String>,
) -> AppResult<Json<InvitePreview>> {
    match invite_info(&st, &code).await? {
        Some(email) => Ok(Json(InvitePreview { server_name: server_name(&st).await?, email })),
        None => Err(AppError::NotFound),
    }
}

pub(crate) fn esc(s: &str) -> String {

    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

const LOGO_SVG: &[u8] = include_bytes!("../../../assets/logo.svg");
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo-256.png");

async fn logo_svg() -> impl IntoResponse {
    ([("content-type", "image/svg+xml"), ("cache-control", "public, max-age=86400")], LOGO_SVG)
}

async fn logo_png() -> impl IntoResponse {
    ([("content-type", "image/png"), ("cache-control", "public, max-age=86400")], LOGO_PNG)
}

fn html_page(body: &str) -> Html<String> {
    Html(format!(
        "<!doctype html><html lang=\"pt-BR\"><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Novinho</title>\
         <link rel=\"icon\" type=\"image/svg+xml\" href=\"/favicon.svg\">\
         <style>body{{margin:0;min-height:100vh;display:grid;place-items:center;background:#313338;color:#dbdee1;\
         font-family:system-ui,sans-serif}}main{{background:#2b2d31;border-radius:8px;padding:32px;max-width:380px;\
         text-align:center}}h1{{color:#f2f3f5;margin:0 0 8px;font-size:22px}}p{{color:#949ba4}}\
         a.b{{display:inline-block;margin-top:16px;padding:10px 20px;border-radius:4px;background:#FFC21A;\
         color:#1e1f22;text-decoration:none;font-weight:600}}a.l{{display:block;margin-top:14px;color:#949ba4}}\
         img.logo{{width:72px;height:72px;border-radius:16px;margin-bottom:16px}}\
         </style></head><body><main><img class=\"logo\" src=\"/logo.svg\" alt=\"Novinho\">{body}</main></body></html>"
    ))
}

/// Corpo HTML dos e-mails (estilos inline, para funcionar nos clientes de e-mail). Os textos
/// recebidos já devem vir escapados; `link` é um endereço nosso, sem caracteres especiais.
pub(crate) fn email_html(base: &str, titulo: &str, intro: &str, botao: &str, link: &str, nota: &str) -> String {

    format!(
        "<!doctype html><html lang=\"pt-BR\"><body style=\"margin:0;padding:24px 12px;background:#f2f3f5;\
         font-family:Segoe UI,Arial,sans-serif;color:#2e3338\">\
         <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\"><tr><td align=\"center\">\
         <table role=\"presentation\" width=\"480\" cellpadding=\"0\" cellspacing=\"0\" style=\"max-width:480px;width:100%;\
         background:#ffffff;border-radius:10px;overflow:hidden\">\
         <tr><td style=\"background:#1e1f22;padding:16px 28px\"><table role=\"presentation\" cellpadding=\"0\" cellspacing=\"0\"><tr>\
         <td><img src=\"{base}/logo.png\" width=\"40\" height=\"40\" alt=\"\" style=\"display:block;border-radius:10px\"></td>\
         <td style=\"padding-left:12px;color:#ffffff;font-size:20px;font-weight:700;font-family:Segoe UI,Arial,sans-serif\">Novinho</td>\
         </tr></table></td></tr>\
         <tr><td style=\"padding:28px\">\
         <h1 style=\"margin:0 0 12px;font-size:20px;line-height:1.3;color:#1e1f22\">{titulo}</h1>\
         <p style=\"margin:0 0 24px;font-size:15px;line-height:1.5;color:#4e5058\">{intro}</p>\
         <p style=\"margin:0 0 24px\"><a href=\"{link}\" style=\"display:inline-block;background:#FFC21A;color:#1e1f22;\
         text-decoration:none;font-weight:600;font-size:16px;padding:12px 28px;border-radius:6px\">{botao}</a></p>\
         <p style=\"margin:0 0 16px;font-size:13px;line-height:1.5;color:#6d6f78\">{nota}</p>\
         <p style=\"margin:0;font-size:12px;line-height:1.5;color:#80848e\">Se o botão não funcionar, copie este endereço \
         no navegador:<br><a href=\"{link}\" style=\"color:#b07f00;word-break:break-all\">{link}</a></p>\
         </td></tr></table>\
         <p style=\"margin:16px 0 0;font-size:12px;color:#80848e\">Se você não esperava esta mensagem, pode ignorá-la.</p>\
         </td></tr></table></body></html>"
    )
}

/// Página do link de convite (https://host/invite/{código}).
async fn invite_page(
    State(st): State<AppState>,
    Path(code): Path<String>,
) -> AppResult<(StatusCode, Html<String>)> {
    let safe_code = esc(&code.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>());
    Ok(match invite_info(&st, &code).await? {
        Some(_) => {
            let name = esc(&server_name(&st).await?);
            (
                StatusCode::OK,
                html_page(&format!(
                    "<p>Você foi convidado para o</p><h1>{name}</h1>\
                     <a class=\"b\" href=\"novinho://invite/{safe_code}\">Criar minha conta</a>\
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
    html_page(
        "<h1>Novinho</h1><p>Baixe o app para Windows. Ele se atualiza sozinho depois de instalado.</p>\
         <p><a class=\"l\" href=\"https://github.com/Caduu0/Novinho-Releases/releases/latest/download/Novinho-Setup.exe\">Baixar o instalador (Windows)</a></p>\
         <p>Se o Windows mostrar um aviso do SmartScreen, clique em “Mais informações” e depois em “Executar assim mesmo”: o app ainda não tem assinatura digital.</p>",
    )
}

async fn insert_invite(
    st: &AppState,
    creator: &User,
    uses: Option<i32>,
    // Validade em dias do convite universal (None = nunca expira).
    universal_days: Option<i32>,
    // Convite único de conta: (e-mail, validade em dias).
    single: Option<(&str, i32)>,
) -> AppResult<InviteResp> {
    let code: String = rand::thread_rng()
        .sample_iter(&Alphanumeric)
        .take(10)
        .map(char::from)
        .collect();
    let now = now_ms();
    let (uses, expires_at, email) = match single {
        Some((email, days)) => (1, Some(now + days as i64 * 86_400_000), Some(email)),
        None => (
            uses.unwrap_or(1).clamp(1, 100),
            universal_days.map(|d| now + d.clamp(1, 365) as i64 * 86_400_000),
            None,
        ),
    };
    sqlx::query(
        "INSERT INTO invites (code, created_by, uses_left, max_uses, created_at, expires_at, email) \
         VALUES ($1,$2,$3,$3,$4,$5,$6)",
    )
    .bind(&code)
    .bind(creator.id)
    .bind(uses)
    .bind(now)
    .bind(expires_at)
    .bind(email)
    .execute(&st.db)
    .await?;
    let resumo = match email {
        Some(e) => format!("único para {e}"),
        None => "universal".to_string(),
    };
    let validade = expires_at.map(|t| format!("{} dia(s)", (t - now) / 86_400_000)).unwrap_or_else(|| "nunca expira".into());
    audit::record(st, Some(creator), "invite_create", &code, &format!("{resumo}\n\nUsos: {uses}\nValidade: {validade}")).await;

    Ok(InviteResp { code, emailed: false })
}

/// Convite para CRIAR conta: dono ou admin do Novinho.
async fn create_account_invite(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<CreateInviteReq>,
) -> AppResult<Json<InviteResp>> {
    require(&st, &u, Perm::CreateInvites).await?;
    let email = match req.email.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(e) => Some(normalize_email(e).ok_or(AppError::BadRequest("e-mail inválido"))?),
        None => None,
    };
    if email.is_none() && req.send {
        return Err(AppError::BadRequest("informe o e-mail para enviar o convite"));
    }
    if req.send && st.mailer.is_none() {
        return Err(AppError::Unavailable("SMTP não configurado neste servidor"));
    }
    let Some(email) = email else {
        return Ok(Json(insert_invite(&st, &u, req.uses, req.days, None).await?));
    };
    let taken: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM users WHERE lower(email) = $1")
        .bind(&email)
        .fetch_optional(&st.db)
        .await?;
    if taken.is_some() {
        return Err(AppError::Conflict("já existe uma conta com este e-mail"));
    }
    let days = req.days.unwrap_or(7).clamp(1, 365);
    let mut resp = insert_invite(&st, &u, None, None, Some((&email, days))).await?;
    if req.send {
        if let Some(m) = &st.mailer {
            let server = server_name(&st).await.unwrap_or_else(|_| "Novinho".into());
            let link = format!("{}/invite/{}", st.public_url, resp.code);
            let quem = if u.display_name.trim().is_empty() { u.username.clone() } else { u.display_name.clone() };
            let validade = if days == 1 { "1 dia".to_string() } else { format!("{days} dias") };
            let text = format!(
                "{quem} convidou você para o {server} no Novinho.\n\n\
                 Para criar sua conta, abra o link:\n{link}\n\n\
                 Use este e-mail ({email}) no cadastro. O convite vale por {validade} e só funciona para este e-mail.\n\n\
                 Se você não esperava este convite, pode ignorar esta mensagem."
            );
            let html = email_html(
                &st.public_url,
                &format!("{} convidou você para o {}", esc(&quem), esc(&server)),
                "O Novinho é um espaço de voz e chat para o grupo. Crie sua conta em um minuto.",
                "Aceitar convite",
                &link,
                &format!(
                    "Use o e-mail <b>{}</b> no cadastro. O convite vale por {validade} e só funciona para este e-mail.",
                    esc(&email)
                ),
            );
            match m.send_html(&email, &format!("{quem} convidou você para o {server}"), text, html).await {
                Ok(()) => resp.emailed = true,
                Err(e) => eprintln!("falha ao enviar convite por e-mail: {e}"),
            }
        }
    }
    Ok(Json(resp))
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
    if req.role == Role::Admin {
        let hidden: Option<(bool,)> = sqlx::query_as("SELECT hidden FROM base_roles WHERE role = 'admin'").fetch_optional(&st.db).await?;
        if hidden.map(|h| h.0).unwrap_or(false) {
            return Err(AppError::BadRequest("o cargo Admin foi excluído"));
        }
    }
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
    let (old_role, new_role) = (base_role_name(&st, target.role).await, base_role_name(&st, req.role).await);
    target.role = req.role;
    let detail = format!("{old_role} → {new_role}\n\nANTES\nCargo: {old_role}\n\nDEPOIS\nCargo: {new_role}");
    audit::record(&st, Some(&u), "role_change", &target.username, &detail).await;
    if old_role != new_role {
        crate::notify::account(&st, target.id, "Seu cargo mudou", &format!("Seu cargo no Novinho mudou de {old_role} para {new_role}.")).await;
    }

    roles_changed(&st).await;
    Ok(Json(target))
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

/// Cria o servidor único com categorias e canais padrão. `owner` = quem se cadastrou primeiro.
async fn create_default_guild(
    st: &AppState,
    tx: &mut sqlx::Transaction<'_, sqlx::Postgres>,
    owner: Id,
) -> AppResult<Id> {
    let gid = st.ids.next();
    let now = now_ms();
    sqlx::query("INSERT INTO guilds (id, name, owner_id, created_at) VALUES ($1,'Novinho',$2,$3)")
        .bind(gid)
        .bind(owner)
        .bind(now)
        .execute(&mut **tx)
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
            .execute(&mut **tx)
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
        .execute(&mut **tx)
        .await?;
    }
    Ok(gid)
}

/// Renomeia o servidor (dono ou admin do Novinho).
async fn rename_guild(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
    Json(req): Json<RenameGuildReq>,
) -> AppResult<Json<Guild>> {
    require(&st, &u, Perm::ManageServer).await?;
    require_member(&st, gid, u.id).await?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let old_name = server_name(&st).await?;
    let r: Option<(i64, String, i64)> =
        sqlx::query_as("UPDATE guilds SET name = $2 WHERE id = $1 RETURNING id, name, owner_id")

            .bind(gid)
            .bind(req.name.trim())
            .fetch_optional(&st.db)
            .await?;
    let Some((id, name, owner_id)) = r else { return Err(AppError::NotFound) };
    let g = Guild { id, name, owner_id };
    audit::record(&st, Some(&u), "guild_rename", &g.name, &format!("Nome: {old_name} → {}", g.name)).await;

    st.publish(gid, None, &Event::GuildUpdate(g.clone()));
    Ok(Json(g))
}

async fn list_channels(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
) -> AppResult<Json<Vec<Channel>>> {
    require_member(&st, gid, u.id).await?;
    let access = crate::extras::Access::load(&st, &u).await?;
    let rows: Vec<(i64, String, String, Option<i64>, i32)> = sqlx::query_as(
        "SELECT id, name, kind, category_id, position FROM channels WHERE guild_id = $1 ORDER BY position, id",
    )
    .bind(gid)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .filter(|(id, _, _, category_id, _)| access.can_view(*id, *category_id))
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
    let access = crate::extras::Access::load(&st, &u).await?;
    Ok(Json(
        rows.into_iter()
            .filter(|(id, _, _)| access.can_view_category(*id))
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
    require(&st, &u, Perm::ManageChannels).await?;
    require_member(&st, gid, u.id).await?;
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
    audit::record(&st, Some(&u), "category_create", &cat.name, "").await;
    st.publish(gid, None, &Event::CategoryCreate(cat.clone()));

    Ok(Json(cat))
}

async fn create_channel(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
    Json(req): Json<CreateChannelReq>,
) -> AppResult<Json<Channel>> {
    require(&st, &u, Perm::ManageChannels).await?;
    require_member(&st, gid, u.id).await?;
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
    let detail = channel_summary(&st, ch.kind.as_str(), ch.category_id).await;
    audit::record(&st, Some(&u), "channel_create", &ch.name, &detail).await;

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
    let access = crate::extras::Access::load(&st, &u).await?;
    let chans: Vec<(i64, Option<i64>)> =
        sqlx::query_as("SELECT id, category_id FROM channels WHERE guild_id = $1 AND kind = 'voice'")
            .bind(gid)
            .fetch_all(&st.db)
            .await?;
    let chans: Vec<Id> = chans.into_iter().filter(|(c, cat)| access.can_view(*c, *cat)).map(|(c, _)| c).collect();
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
            .filter_map(|(channel_id, uid)| {
                users.get(&uid).map(|user| {
                    let (forced_mic, forced_deaf) = st.presence.forced_of(uid);
                    VoiceState { channel_id, user: user.clone(), forced_mic, forced_deaf }
                })
            })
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
/// Nome do canal para os logs ("#geral"); se já não existe, o id.
pub(crate) async fn channel_label(st: &AppState, id: Id) -> String {
    let r: Option<(String,)> = sqlx::query_as("SELECT name FROM channels WHERE id = $1").bind(id).fetch_optional(&st.db).await.ok().flatten();
    r.map(|(n,)| n).unwrap_or_else(|| id.to_string())
}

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
        crate::extras::require_view(&st, &u, cid).await?;
        new_guild = Some(gid);
    }
    let prev = st.presence.set_voice(u.id, req.channel_id);
    // o cliente repete este aviso de tempos em tempos (para o servidor nunca perder quem está na call):
    // se nada mudou, não há o que avisar aos outros.
    if prev == req.channel_id {
        return Ok(StatusCode::NO_CONTENT);
    }
    if prev != req.channel_id {
        if let Some(p) = prev {
            audit::record(&st, Some(&u), "voice_leave", &channel_label(&st, p).await, "").await;
        }
        if let Some(c) = req.channel_id {
            audit::record(&st, Some(&u), "voice_join", &channel_label(&st, c).await, "").await;
        }
    }
    if let Some(p) = prev {
        if let Some((pg, _)) = guild_of_channel(&st, p).await? {
            if Some(pg) != new_guild {
                st.publish(pg, None, &Event::VoiceUpdate { guild_id: pg, channel_id: None, user: u.clone() });
            }
        }
    }
    if let (Some(gid), Some(cid)) = (new_guild, req.channel_id) {
        crate::extras::publish_channel(&st, gid, cid, &Event::VoiceUpdate { guild_id: gid, channel_id: Some(cid), user: u }).await;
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
    /// Cada um publica no próprio perfil se está com o mic/fone mudo (ícone para os outros).
    #[serde(rename = "canUpdateOwnMetadata")]
    can_update_own_metadata: bool,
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
    crate::extras::require_view(&st, &u, cid).await?;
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
            can_update_own_metadata: true,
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
pub(crate) async fn channel_guild(st: &AppState, channel_id: Id, user_id: Id) -> AppResult<Id> {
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
    crate::extras::require_view(&st, &u, cid).await?;
    let limit = q.limit.unwrap_or(50).clamp(1, 100);
    // LEFT JOIN: mensagens de contas removidas continuam, com autor "removido".
    let rows: Vec<(i64, Option<i64>, String, i64, Option<String>, Option<String>, Option<String>, bool)> = sqlx::query_as(
        "SELECT m.id, m.author_id, m.content, m.created_at, u.username, u.display_name, u.role, (m.edited_at IS NOT NULL) \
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
    crate::extras::require_view(&st, &u, cid).await?;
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
        edited: false,
    };
    sqlx::query("INSERT INTO messages (id, channel_id, author_id, content, created_at) VALUES ($1,$2,$3,$4,$5)")
        .bind(msg.id)
        .bind(cid)
        .bind(msg.author.id)
        .bind(&msg.content)
        .bind(msg.created_at)
        .execute(&st.db)
        .await?;
    crate::extras::publish_channel(&st, gid, cid, &Event::MessageCreate(msg.clone())).await;
    Ok(Json(msg))
}

// ---------- cargos personalizados ----------

async fn my_perms(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<MyPerms>> {
    let mut perms: Vec<String> = perms_of(&st, &u).await?.into_iter().map(|p| p.as_str().to_string()).collect();
    perms.sort();
    Ok(Json(MyPerms { perms }))
}

fn parse_perms(list: &[String]) -> AppResult<HashSet<Perm>> {
    list.iter().map(|p| Perm::parse(p).ok_or(AppError::BadRequest("permissão desconhecida"))).collect()
}

pub(crate) fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

fn role_def(id: Id, name: String, color: String, perms: Vec<String>) -> RoleDef {
    RoleDef { id, name, color, perms, members: 0, base: String::new() }
}

async fn load_role(st: &AppState, id: Id) -> AppResult<RoleDef> {
    let r: Option<(i64, String, String, Vec<String>)> =
        sqlx::query_as("SELECT id, name, color, perms FROM roles WHERE id = $1").bind(id).fetch_optional(&st.db).await?;
    r.map(|(id, n, c, p)| role_def(id, n, c, p)).ok_or(AppError::NotFound)
}

/// Ninguém concede nem mexe em permissão que não tem (sem escalar privilégio).
fn within(mine: &HashSet<Perm>, list: &[String]) -> AppResult<()> {
    if parse_perms(list)?.is_subset(mine) { Ok(()) } else { Err(AppError::Forbidden) }
}

async fn list_roles(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<RoleDef>>> {
    require_any_admin(&st, &u).await?;
    let rows: Vec<(i64, String, String, Vec<String>, i64)> = sqlx::query_as(
        "SELECT r.id, r.name, r.color, r.perms, (SELECT count(*) FROM user_roles ur WHERE ur.role_id = r.id)          FROM roles r ORDER BY r.id",
    )
    .fetch_all(&st.db)
    .await?;
    let mut out = base_role_defs(&st, true).await?;
    out.extend(rows.into_iter().map(|(id, n, c, p, m)| RoleDef { members: m, ..role_def(id, n, c, p) }));
    Ok(Json(out))
}

fn base_key(id: Id) -> Option<&'static str> {
    match id {
        1 => Some("owner"),
        2 => Some("admin"),
        3 => Some("member"),
        _ => None,
    }
}

/// Os cargos base (ids 1, 2, 3) com nome, cor e permissões efetivas. Excluídos ficam de fora.
async fn base_role_defs(st: &AppState, with_counts: bool) -> AppResult<Vec<RoleDef>> {
    let rows: Vec<(String, String, String, bool)> =
        sqlx::query_as("SELECT role, name, color, hidden FROM base_roles").fetch_all(&st.db).await?;
    let mut out = Vec::new();
    for (idx, key) in ["owner", "admin", "member"].into_iter().enumerate() {
        let Some((_, name, color, hidden)) = rows.iter().find(|r| r.0 == key).cloned() else { continue };
        if hidden {
            continue;
        }
        let mut perms: Vec<String> =
            base_perm_set(st, Role::parse(key)).await?.into_iter().map(|p| p.as_str().to_string()).collect();
        perms.sort();
        let members = if with_counts {
            let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE role = $1").bind(key).fetch_one(&st.db).await?;
            n
        } else {
            0
        };
        out.push(RoleDef { id: idx as i64 + 1, name, color, perms, members, base: key.to_string() });
    }
    Ok(out)
}

/// Nome e cor dos cargos base, para qualquer pessoa logada (aparecem na lista de membros e no perfil).
async fn base_roles(State(st): State<AppState>, Auth(_u): Auth) -> AppResult<Json<Vec<RoleDef>>> {
    Ok(Json(base_role_defs(&st, false).await?))
}

async fn create_role(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<RoleReq>,
) -> AppResult<Json<RoleDef>> {
    let mine = perms_of(&st, &u).await?;
    if !mine.contains(&Perm::ManageRoles) {
        return Err(AppError::Forbidden);
    }
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let color = req.color.clone().unwrap_or_else(|| "#5865f2".into());
    if !valid_color(&color) {
        return Err(AppError::BadRequest("cor inválida (use #rrggbb)"));
    }
    within(&mine, &req.perms)?;
    let mut perms: Vec<String> = parse_perms(&req.perms)?.into_iter().map(|p| p.as_str().to_string()).collect();
    perms.sort();
    let id = st.ids.next();
    let res = sqlx::query("INSERT INTO roles (id, name, color, perms, created_at) VALUES ($1,$2,$3,$4,$5)")
        .bind(id)
        .bind(req.name.trim())
        .bind(&color)
        .bind(&perms)
        .bind(now_ms())
        .execute(&st.db)
        .await;
    if let Err(sqlx::Error::Database(e)) = &res {
        if e.is_unique_violation() {
            return Err(AppError::Conflict("já existe um cargo com esse nome"));
        }
    }
    res?;
    let snap = audit::RoleSnap { name: req.name.trim().to_string(), color: color.clone(), perms: perms.clone() };
    let detail = format!("{} permissão(ões)\n\n{}", perms.len(), audit::role_snapshot(&snap));
    audit::record(&st, Some(&u), "role_create", req.name.trim(), &detail).await;

    Ok(Json(role_def(id, req.name.trim().to_string(), color, perms)))
}

async fn update_role(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(id): Path<Id>,
    Json(req): Json<RoleReq>,
) -> AppResult<Json<RoleDef>> {
    let mine = perms_of(&st, &u).await?;
    if !mine.contains(&Perm::ManageRoles) {
        return Err(AppError::Forbidden);
    }
    if let Some(key) = base_key(id) {
        return update_base_role(&st, &u, &mine, key, req).await;
    }
    let old = load_role(&st, id).await?;
    within(&mine, &old.perms)?;
    within(&mine, &req.perms)?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let color = req.color.clone().unwrap_or_else(|| old.color.clone());
    if !valid_color(&color) {
        return Err(AppError::BadRequest("cor inválida (use #rrggbb)"));
    }
    let mut perms: Vec<String> = parse_perms(&req.perms)?.into_iter().map(|p| p.as_str().to_string()).collect();
    perms.sort();
    let res = sqlx::query("UPDATE roles SET name = $2, color = $3, perms = $4 WHERE id = $1")
        .bind(id)
        .bind(req.name.trim())
        .bind(&color)
        .bind(&perms)
        .execute(&st.db)
        .await;
    if let Err(sqlx::Error::Database(e)) = &res {
        if e.is_unique_violation() {
            return Err(AppError::Conflict("já existe um cargo com esse nome"));
        }
    }
    res?;
    let detail = audit::role_diff(
        &audit::RoleSnap { name: old.name, color: old.color, perms: old.perms },
        &audit::RoleSnap { name: req.name.trim().to_string(), color: color.clone(), perms: perms.clone() },
    );
    audit::record(&st, Some(&u), "role_update", req.name.trim(), &detail).await;

    roles_changed(&st).await;
    Ok(Json(role_def(id, req.name.trim().to_string(), color, perms)))
}

/// Edita nome, cor e permissões de um cargo base. As do dono ficam sempre completas (sem trancar ninguém).
async fn update_base_role(
    st: &AppState,
    u: &User,
    mine: &HashSet<Perm>,
    key: &'static str,
    req: RoleReq,
) -> AppResult<Json<RoleDef>> {
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let color = req.color.clone().ok_or(AppError::BadRequest("cor inválida (use #rrggbb)"))?;
    if !valid_color(&color) {
        return Err(AppError::BadRequest("cor inválida (use #rrggbb)"));
    }
    let clash: Option<(i64,)> = sqlx::query_as(
        "SELECT 1 FROM (SELECT lower(name) AS n FROM roles UNION ALL SELECT lower(name) FROM base_roles WHERE role <> $2 AND NOT hidden) x WHERE n = lower($1)",
    )
    .bind(req.name.trim())
    .bind(key)
    .fetch_optional(&st.db)
    .await?;
    if clash.is_some() {
        return Err(AppError::Conflict("já existe um cargo com esse nome"));
    }
    let perms: Option<Vec<String>> = if key == "owner" {
        None
    } else {
        within(mine, &req.perms)?;
        let mut p: Vec<String> = parse_perms(&req.perms)?.into_iter().map(|p| p.as_str().to_string()).collect();
        p.sort();
        Some(p)
    };
    let old = base_role_defs(st, false).await?.into_iter().find(|r| r.base == key).ok_or(AppError::NotFound)?;
    sqlx::query("UPDATE base_roles SET name = $2, color = $3, perms = $4 WHERE role = $1")

        .bind(key)
        .bind(req.name.trim())
        .bind(&color)
        .bind(&perms)
        .execute(&st.db)
        .await?;
    roles_changed(st).await;
    let all = base_role_defs(st, true).await?;
    if let Some(now) = all.iter().find(|r| r.base == key) {
        let detail = audit::role_diff(
            &audit::RoleSnap { name: old.name, color: old.color, perms: old.perms },
            &audit::RoleSnap { name: now.name.clone(), color: now.color.clone(), perms: now.perms.clone() },
        );
        audit::record(st, Some(u), "role_update", &now.name, &detail).await;
    }

    all.into_iter().find(|r| r.base == key).map(Json).ok_or(AppError::NotFound)
}

async fn delete_role(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(id): Path<Id>,
) -> AppResult<Json<Health>> {
    let mine = perms_of(&st, &u).await?;
    if !mine.contains(&Perm::ManageRoles) {
        return Err(AppError::Forbidden);
    }
    match base_key(id) {
        Some("owner") => return Err(AppError::BadRequest("o cargo Dono não pode ser excluído")),
        Some("member") => return Err(AppError::BadRequest("Membro é o cargo padrão e não pode ser excluído")),
        Some(_) => {
            // Excluir o Admin: quem era admin vira membro e o cargo some das listas.
            let old = base_role_defs(&st, true).await?.into_iter().find(|r| r.base == "admin");
            sqlx::query("UPDATE users SET role = 'member' WHERE role = 'admin'").execute(&st.db).await?;
            sqlx::query("UPDATE base_roles SET hidden = TRUE WHERE role = 'admin'").execute(&st.db).await?;
            if let Some(r) = old {
                let name = r.name.clone();
                let detail = deleted_role_detail(r.members, audit::RoleSnap { name: r.name, color: r.color, perms: r.perms });
                audit::record(&st, Some(&u), "role_delete", &name, &detail).await;
            }

            roles_changed(&st).await;
            return Ok(Json(Health { status: "ok".into(), version: String::new() }));
        }
        None => {}
    }
    let old = load_role(&st, id).await?;
    within(&mine, &old.perms)?;
    let (members,): (i64,) = sqlx::query_as("SELECT count(*) FROM user_roles WHERE role_id = $1").bind(id).fetch_one(&st.db).await?;
    sqlx::query("DELETE FROM roles WHERE id = $1").bind(id).execute(&st.db).await?;
    let name = old.name.clone();
    let detail = deleted_role_detail(members, audit::RoleSnap { name: old.name, color: old.color, perms: old.perms });
    audit::record(&st, Some(&u), "role_delete", &name, &detail).await;

    roles_changed(&st).await;
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

async fn assign_role(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path((username, role_id)): Path<(String, Id)>,
) -> AppResult<Json<AdminUser>> {
    change_role(st, u, username, role_id, true).await
}

async fn unassign_role(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path((username, role_id)): Path<(String, Id)>,
) -> AppResult<Json<AdminUser>> {
    change_role(st, u, username, role_id, false).await
}

async fn change_role(st: AppState, u: User, username: String, role_id: Id, add: bool) -> AppResult<Json<AdminUser>> {
    let mine = perms_of(&st, &u).await?;
    if !mine.contains(&Perm::ManageRoles) {
        return Err(AppError::Forbidden);
    }
    let target = find_user(&st, &username).await?;
    if target.id == u.id && u.role != Role::Owner {
        return Err(AppError::Forbidden); // ninguém se dá cargo
    }
    if target.id != u.id && !can_act_on(&st, &u, &target).await? {
        return Err(AppError::Forbidden);
    }
    let role = load_role(&st, role_id).await?;
    within(&mine, &role.perms)?;
    let before = custom_role_names(&st, target.id).await?;
    if add {

        sqlx::query("INSERT INTO user_roles (user_id, role_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
            .bind(target.id)
            .bind(role_id)
            .execute(&st.db)
            .await?;
    } else {
        sqlx::query("DELETE FROM user_roles WHERE user_id = $1 AND role_id = $2")
            .bind(target.id)
            .bind(role_id)
            .execute(&st.db)
            .await?;
    }
    let after = custom_role_names(&st, target.id).await?;
    let detail = format!("{}\n\nANTES\nCargos extras: {before}\n\nDEPOIS\nCargos extras: {after}", role.name);
    audit::record(&st, Some(&u), if add { "role_assign" } else { "role_unassign" }, &target.username, &detail).await;
    if before != after {
        let verb = if add { "recebeu" } else { "perdeu" };
        crate::notify::account(&st, target.id, "Seus cargos mudaram", &format!("Você {verb} o cargo {} no Novinho.", role.name)).await;
    }

    roles_changed(&st).await;
    Ok(Json(admin_user_by_id(&st, target.id).await?))
}

/// Avisa quem está conectado que cargos/permissões mudaram (atualiza painel e listas na hora).
async fn roles_changed(st: &AppState) {
    let gid: Option<(Id,)> = sqlx::query_as("SELECT id FROM guilds ORDER BY id LIMIT 1")
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten();
    if let Some((gid,)) = gid {
        st.publish(gid, None, &Event::RolesChanged { guild_id: gid });
    }
}

// ---------- desativar conta ----------

async fn set_disabled(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
    Json(req): Json<SetDisabledReq>,
) -> AppResult<Json<AdminUser>> {
    require(&st, &u, Perm::DisableUsers).await?;
    let target = find_user(&st, &username).await?;
    if target.id == u.id {
        return Err(AppError::BadRequest("você não pode desativar a própria conta"));
    }
    if !can_act_on(&st, &u, &target).await? {
        return Err(AppError::Forbidden);
    }
    if req.disabled && target.role == Role::Owner {
        let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM users WHERE role = 'owner' AND NOT disabled")
            .fetch_one(&st.db)
            .await?;
        if n <= 1 {
            return Err(AppError::Conflict("precisa existir pelo menos um dono ativo"));
        }
    }
    let (was,): (bool,) = sqlx::query_as("SELECT disabled FROM users WHERE id = $1").bind(target.id).fetch_one(&st.db).await?;
    sqlx::query("UPDATE users SET disabled = $2 WHERE id = $1")

        .bind(target.id)
        .bind(req.disabled)
        .execute(&st.db)
        .await?;
    if req.disabled {
        sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(target.id).execute(&st.db).await?;
        st.kick_user(target.id);
    }
    let label = |d: bool| if d { "desativada" } else { "ativa" };
    let detail = format!("Conta: {} → {}", label(was), label(req.disabled));
    audit::record(&st, Some(&u), if req.disabled { "user_disable" } else { "user_enable" }, &target.username, &detail).await;
    if was != req.disabled {
        let (title, text) = if req.disabled {
            ("Sua conta foi desativada", "Um administrador desativou a sua conta do Novinho. Fale com ele para saber o motivo.")
        } else {
            ("Sua conta foi reativada", "Um administrador reativou a sua conta. Você já pode entrar no Novinho.")
        };
        crate::notify::account(&st, target.id, title, text).await;
    }

    Ok(Json(admin_user_by_id(&st, target.id).await?))
}

// ---------- editar / excluir canal ----------

async fn update_channel(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    Json(req): Json<UpdateChannelReq>,
) -> AppResult<Json<Channel>> {
    require(&st, &u, Perm::ManageChannels).await?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let old_name = channel_label(&st, cid).await;
    let r: Option<(i64, i64, String, String, Option<i64>, i32)> = sqlx::query_as(
        "UPDATE channels SET name = $2 WHERE id = $1 RETURNING id, guild_id, name, kind, category_id, position",

    )
    .bind(cid)
    .bind(req.name.trim())
    .fetch_optional(&st.db)
    .await?;
    let Some((id, guild_id, name, kind, category_id, position)) = r else { return Err(AppError::NotFound) };
    let kind = ChannelKind::parse(&kind).ok_or(AppError::Internal("tipo de canal".into()))?;
    let ch = Channel { id, guild_id, name, kind, category_id, position };
    audit::record(&st, Some(&u), "channel_update", &ch.name, &format!("Nome: {old_name} → {}", ch.name)).await;

    st.publish(guild_id, None, &Event::ChannelUpdate(ch.clone()));
    Ok(Json(ch))
}

async fn delete_channel(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
) -> AppResult<Json<Health>> {
    require(&st, &u, Perm::ManageChannels).await?;
    let r: Option<(i64, String, String, Option<i64>)> =
        sqlx::query_as("DELETE FROM channels WHERE id = $1 RETURNING guild_id, name, kind, category_id")
            .bind(cid)
            .fetch_optional(&st.db)
            .await?;
    let Some((guild_id, name, kind, category_id)) = r else { return Err(AppError::NotFound) };

    sqlx::query("DELETE FROM channel_access WHERE target_kind = 'channel' AND target_id = $1").bind(cid).execute(&st.db).await?;
    let detail = channel_summary(&st, &kind, category_id).await;
    audit::record(&st, Some(&u), "channel_delete", &name, &detail).await;

    st.publish(guild_id, None, &Event::ChannelDelete { guild_id, channel_id: cid });
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

// ---------- moderar a call ----------

/// Desconecta alguém da call (`channel_id: null`) ou a leva para outro canal de voz.
async fn voice_move(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<VoiceMoveReq>,
) -> AppResult<StatusCode> {
    require(&st, &u, Perm::MoveMembers).await?;
    let target = find_user(&st, &req.username).await?;
    if target.role == Role::Owner && u.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    let Some(cur) = st.presence.voice_of(target.id) else {
        return Err(AppError::Conflict("a pessoa não está em uma call"));
    };
    let Some((gid, _)) = guild_of_channel(&st, cur).await? else { return Err(AppError::NotFound) };
    match req.channel_id {
        None => {
            st.presence.set_voice(target.id, None);
            st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: None, user: target.clone() });
            let from = channel_label(&st, cur).await;
            audit::record(&st, Some(&u), "voice_disconnect", &target.username, &format!("Estava em: {from}")).await;

        }
        Some(cid) => {
            let Some((g2, kind)) = guild_of_channel(&st, cid).await? else { return Err(AppError::NotFound) };
            if kind != "voice" || g2 != gid {
                return Err(AppError::BadRequest("canal de voz inválido"));
            }
            if cid != cur {
                st.presence.set_voice(target.id, Some(cid));
                st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: Some(cid), user: target.clone() });
                let detail = format!("{} → {}", channel_label(&st, cur).await, channel_label(&st, cid).await);
                audit::record(&st, Some(&u), "voice_move", &target.username, &detail).await;

            }
        }
    }
    st.send_to(target.id, &Event::VoiceForce { channel_id: req.channel_id });
    Ok(StatusCode::NO_CONTENT)
}


/// Muta/desmuta o microfone e/ou o fone de alguém na call, para todos (exige "Mutar pessoas").
async fn voice_mute(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<VoiceMuteReq>,
) -> AppResult<StatusCode> {
    require(&st, &u, Perm::MuteMembers).await?;
    let target = find_user(&st, &req.username).await?;
    if target.role == Role::Owner && u.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    let Some(call) = st.presence.voice_of(target.id) else {
        return Err(AppError::Conflict("a pessoa não está em uma call"));
    };
    let (mic, deaf) = st.presence.force_mute(target.id, req.mic, req.deaf);
    st.send_to(target.id, &Event::VoiceMuteForce { mic, deaf });
    // todo mundo busca a lista da call de novo e silencia a pessoa do seu lado, mesmo que o app
    // dela não obedeça ao aviso
    if let Some((gid, _)) = guild_of_channel(&st, call).await? {
        st.publish(gid, None, &Event::LayoutChanged { guild_id: gid });
    }

    let what = match (req.mic, req.deaf) {
        (Some(true), _) => "mutou o microfone",
        (Some(false), _) => "desmutou o microfone",
        (_, Some(true)) => "mutou o fone",
        _ => "desmutou o fone",
    };
    audit::record(&st, Some(&u), "voice_mute", &target.username, what).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- reordenar / excluir categorias ----------

/// Renumera `ids` (na ordem dada) como posições 0..n da tabela (channels ou categories).
async fn renumber(st: &AppState, table: &str, ids: &[Id]) -> AppResult<()> {
    for (i, id) in ids.iter().enumerate() {
        sqlx::query(&format!("UPDATE {table} SET position = $2 WHERE id = $1"))
            .bind(id)
            .bind(i as i32)
            .execute(&st.db)
            .await?;
    }
    Ok(())
}

async fn move_channel(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    Json(req): Json<MoveChannelReq>,
) -> AppResult<StatusCode> {
    require(&st, &u, Perm::ManageChannels).await?;
    let Some((gid, _)) = guild_of_channel(&st, cid).await? else { return Err(AppError::NotFound) };
    if let Some(cat) = req.category_id {
        let ok: Option<(i64,)> = sqlx::query_as("SELECT id FROM categories WHERE id = $1 AND guild_id = $2")
            .bind(cat)
            .bind(gid)
            .fetch_optional(&st.db)
            .await?;
        if ok.is_none() {
            return Err(AppError::NotFound);
        }
    }
    let mut sibs: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM channels WHERE guild_id = $1 AND category_id IS NOT DISTINCT FROM $2 AND id <> $3 ORDER BY position, id",
    )
    .bind(gid)
    .bind(req.category_id)
    .bind(cid)
    .fetch_all(&st.db)
    .await?;
    let at = (req.position.max(0) as usize).min(sibs.len());
    sibs.insert(at, (cid,));
    sqlx::query("UPDATE channels SET category_id = $2 WHERE id = $1")
        .bind(cid)
        .bind(req.category_id)
        .execute(&st.db)
        .await?;
    let ids: Vec<Id> = sibs.into_iter().map(|(i,)| i).collect();
    renumber(&st, "channels", &ids).await?;
    let name = channel_label(&st, cid).await;
    let place = category_label(&st, req.category_id).await;
    audit::record(&st, Some(&u), "channel_move", &name, &format!("Categoria: {place} · posição {}", at + 1)).await;

    st.publish(gid, None, &Event::LayoutChanged { guild_id: gid });
    Ok(StatusCode::NO_CONTENT)
}

async fn move_category(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    Json(req): Json<MoveCategoryReq>,
) -> AppResult<StatusCode> {
    require(&st, &u, Perm::ManageChannels).await?;
    let r: Option<(i64,)> = sqlx::query_as("SELECT guild_id FROM categories WHERE id = $1")
        .bind(cid)
        .fetch_optional(&st.db)
        .await?;
    let Some((gid,)) = r else { return Err(AppError::NotFound) };
    let mut sibs: Vec<(i64,)> =
        sqlx::query_as("SELECT id FROM categories WHERE guild_id = $1 AND id <> $2 ORDER BY position, id")
            .bind(gid)
            .bind(cid)
            .fetch_all(&st.db)
            .await?;
    let at = (req.position.max(0) as usize).min(sibs.len());
    sibs.insert(at, (cid,));
    let ids: Vec<Id> = sibs.into_iter().map(|(i,)| i).collect();
    renumber(&st, "categories", &ids).await?;
    let name = category_label(&st, Some(cid)).await;
    audit::record(&st, Some(&u), "category_move", &name, &format!("Nova posição: {}", at + 1)).await;

    st.publish(gid, None, &Event::LayoutChanged { guild_id: gid });
    Ok(StatusCode::NO_CONTENT)
}

/// Exclui a categoria e os canais dentro dela (com as mensagens).
async fn delete_category(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
) -> AppResult<StatusCode> {
    require(&st, &u, Perm::ManageChannels).await?;
    let r: Option<(i64, String)> = sqlx::query_as("SELECT guild_id, name FROM categories WHERE id = $1")
        .bind(cid)
        .fetch_optional(&st.db)
        .await?;
    let Some((gid, name)) = r else { return Err(AppError::NotFound) };
    let chans: Vec<(i64, String)> = sqlx::query_as("SELECT id, name FROM channels WHERE category_id = $1 ORDER BY position, id")
        .bind(cid)
        .fetch_all(&st.db)
        .await?;
    for (ch, _) in &chans {
        for (_, uid) in st.presence.voice_in(&[*ch]) {

            st.presence.set_voice(uid, None);
            st.send_to(uid, &Event::VoiceForce { channel_id: None });
        }
    }
    for (ch, _) in &chans {
        sqlx::query("DELETE FROM channel_access WHERE target_kind = 'channel' AND target_id = $1").bind(ch).execute(&st.db).await?;

    }
    sqlx::query("DELETE FROM channel_access WHERE target_kind = 'category' AND target_id = $1").bind(cid).execute(&st.db).await?;
    sqlx::query("DELETE FROM channels WHERE category_id = $1").bind(cid).execute(&st.db).await?;
    sqlx::query("DELETE FROM categories WHERE id = $1").bind(cid).execute(&st.db).await?;
    let names = chans.iter().map(|c| c.1.as_str()).collect::<Vec<_>>().join(", ");
    let detail = format!("{} canal(is) excluído(s)\n\nCanais que existiam: {}", chans.len(), if names.is_empty() { "nenhum" } else { &names });
    audit::record(&st, Some(&u), "category_delete", &name, &detail).await;

    st.publish(gid, None, &Event::LayoutChanged { guild_id: gid });
    Ok(StatusCode::NO_CONTENT)
}


/// Renomeia uma categoria.
async fn update_category(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    Json(req): Json<UpdateChannelReq>,
) -> AppResult<StatusCode> {
    require(&st, &u, Perm::ManageChannels).await?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let old: Option<(i64, String)> = sqlx::query_as("SELECT guild_id, name FROM categories WHERE id = $1")
        .bind(cid)
        .fetch_optional(&st.db)
        .await?;
    let Some((gid, old_name)) = old else { return Err(AppError::NotFound) };
    let name = req.name.trim();
    sqlx::query("UPDATE categories SET name = $2 WHERE id = $1").bind(cid).bind(name).execute(&st.db).await?;
    audit::record(&st, Some(&u), "category_update", name, &format!("Nome: {old_name} → {name}")).await;
    st.publish(gid, None, &Event::LayoutChanged { guild_id: gid });
    Ok(StatusCode::NO_CONTENT)
}

// ---------- apoio dos logs ----------

async fn base_role_name(st: &AppState, role: Role) -> String {
    let r: Option<(String,)> =
        sqlx::query_as("SELECT name FROM base_roles WHERE role = $1").bind(role.as_str()).fetch_optional(&st.db).await.ok().flatten();
    r.map(|r| r.0).unwrap_or_else(|| role.as_str().to_string())
}

async fn custom_role_names(st: &AppState, user: Id) -> AppResult<String> {
    let rows: Vec<(String,)> =
        sqlx::query_as("SELECT r.name FROM roles r JOIN user_roles ur ON ur.role_id = r.id WHERE ur.user_id = $1 ORDER BY r.name")
            .bind(user)
            .fetch_all(&st.db)
            .await?;
    Ok(if rows.is_empty() { "nenhum".into() } else { rows.into_iter().map(|r| r.0).collect::<Vec<_>>().join(", ") })
}

fn deleted_role_detail(members: i64, snap: audit::RoleSnap) -> String {
    format!("{members} pessoa(s) tinham o cargo\n\nANTES\n{}\nPessoas com o cargo: {members}", audit::role_snapshot(&snap))
}

async fn category_label(st: &AppState, id: Option<Id>) -> String {
    let Some(id) = id else { return "sem categoria".into() };
    let r: Option<(String,)> = sqlx::query_as("SELECT name FROM categories WHERE id = $1").bind(id).fetch_optional(&st.db).await.ok().flatten();
    r.map(|r| r.0).unwrap_or_else(|| "sem categoria".into())
}

async fn channel_summary(st: &AppState, kind: &str, category: Option<Id>) -> String {
    let tipo = if kind == "voice" { "voz" } else { "texto" };
    format!("Canal de {tipo} · categoria: {}", category_label(st, category).await)
}

// ---------- melhorias (caderno de pedidos do painel admin, em lotes) ----------


const IMP_KINDS: [&str; 4] = ["bug", "novo", "visual", "melhoria"];
const IMP_FILE_MAX: usize = 6 * 1024 * 1024;
const IMP_FILES_PER_ITEM: i64 = 12;

type ImpRow = (i64, String, String, Option<String>, Option<i32>, Option<i64>, String, i64, i64);

fn clean_kind(k: &str) -> AppResult<String> {
    let k = if k.trim().is_empty() { "melhoria" } else { k.trim() };
    if IMP_KINDS.contains(&k) { Ok(k.to_string()) } else { Err(AppError::BadRequest("tipo inválido")) }
}

fn clean_area(a: Option<String>) -> AppResult<Option<String>> {
    let a = a.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if a.as_ref().is_some_and(|s| s.chars().count() > 60) {
        return Err(AppError::BadRequest("use até 60 caracteres na área"));
    }
    Ok(a)
}

async fn load_improvements(st: &AppState, rows: Vec<ImpRow>) -> AppResult<Vec<Improvement>> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<i64> = rows.iter().map(|r| r.0).collect();
    let files: Vec<(i64, i64, String, String, i64)> = sqlx::query_as(
        "SELECT id, improvement_id, name, mime, octet_length(data)::bigint FROM improvement_files \
         WHERE improvement_id = ANY($1) ORDER BY created_at, id",
    )
    .bind(&ids)
    .fetch_all(&st.db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, body, kind, area, batch, sent_at, author, created_at, updated_at)| Improvement {
            id,
            body,
            kind,
            area,
            batch,
            sent_at,
            author,
            created_at,
            updated_at,
            files: files
                .iter()
                .filter(|f| f.1 == id)
                .map(|f| ImprovementFile { id: f.0, name: f.2.clone(), mime: f.3.clone(), size: f.4 })
                .collect(),
        })
        .collect())
}

const IMP_COLS: &str = "id, body, kind, area, batch, sent_at, author, created_at, updated_at";

async fn load_improvement(st: &AppState, id: Id) -> AppResult<Improvement> {
    let r: Option<ImpRow> = sqlx::query_as(&format!("SELECT {IMP_COLS} FROM improvements WHERE id = $1"))
        .bind(id)
        .fetch_optional(&st.db)
        .await?;
    let Some(r) = r else { return Err(AppError::NotFound) };
    Ok(load_improvements(st, vec![r]).await?.remove(0))
}

/// Todos os pedidos, do mais antigo ao mais novo (ordem de conversa).
async fn list_improvements(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<ImprovementsList>> {
    require_tab(&st, &u, &[6]).await?;
    let rows: Vec<ImpRow> = sqlx::query_as(&format!("SELECT {IMP_COLS} FROM improvements ORDER BY created_at, id LIMIT 2000"))
        .fetch_all(&st.db)
        .await?;
    let (max,): (i32,) = sqlx::query_as("SELECT coalesce(max(batch), 0) FROM improvements").fetch_one(&st.db).await?;
    let areas: Vec<(String,)> =
        sqlx::query_as("SELECT DISTINCT area FROM improvements WHERE area IS NOT NULL ORDER BY area").fetch_all(&st.db).await?;
    Ok(Json(ImprovementsList {
        items: load_improvements(&st, rows).await?,
        next_batch: max + 1,
        areas: areas.into_iter().map(|a| a.0).collect(),
    }))
}

async fn add_improvement(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<ImprovementReq>,
) -> AppResult<Json<Improvement>> {
    require_tab(&st, &u, &[6]).await?;
    let body = req.body.trim().to_string();
    if body.chars().count() > 5000 {
        return Err(AppError::BadRequest("use até 5000 caracteres"));
    }
    let kind = clean_kind(&req.kind)?;
    let area = clean_area(req.area)?;
    let id = st.ids.next();
    let now = now_ms();
    let author = if u.display_name.trim().is_empty() { u.username.clone() } else { u.display_name.clone() };
    sqlx::query(
        "INSERT INTO improvements (id, body, kind, area, author, created_at, updated_at) VALUES ($1,$2,$3,$4,$5,$6,$6)",
    )
    .bind(id)
    .bind(&body)
    .bind(&kind)
    .bind(&area)
    .bind(&author)
    .bind(now)
    .execute(&st.db)
    .await?;
    audit::record(&st, Some(&u), "improvement_add", &id.to_string(), &kind).await;
    Ok(Json(load_improvement(&st, id).await?))
}

async fn update_improvement(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(id): Path<Id>,
    Json(req): Json<ImprovementUpdateReq>,
) -> AppResult<Json<Improvement>> {
    require_tab(&st, &u, &[6]).await?;
    let cur = load_improvement(&st, id).await?;
    let body = match req.body {
        Some(b) => {
            let b = b.trim().to_string();
            if b.chars().count() > 5000 {
                return Err(AppError::BadRequest("use até 5000 caracteres"));
            }
            b
        }
        None => cur.body,
    };
    let kind = match req.kind {
        Some(k) => clean_kind(&k)?,
        None => cur.kind,
    };
    let area = match req.area {
        Some(a) => clean_area(Some(a))?,
        None => cur.area,
    };
    sqlx::query("UPDATE improvements SET body = $2, kind = $3, area = $4, updated_at = $5 WHERE id = $1")
        .bind(id)
        .bind(&body)
        .bind(&kind)
        .bind(&area)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    Ok(Json(load_improvement(&st, id).await?))
}

/// Fecha o lote aberto: todos os pedidos sem lote recebem o próximo número.
async fn close_improvements(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<CloseBatchResp>> {
    require_tab(&st, &u, &[6]).await?;
    let (max,): (i32,) = sqlx::query_as("SELECT coalesce(max(batch), 0) FROM improvements").fetch_one(&st.db).await?;
    let batch = max + 1;
    let r = sqlx::query("UPDATE improvements SET batch = $1, sent_at = $2, updated_at = $2 WHERE batch IS NULL")
        .bind(batch)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::BadRequest("não há pedidos abertos para marcar como aplicados"));
    }
    audit::record(&st, Some(&u), "improvement_batch", &batch.to_string(), &format!("{} pedidos", r.rows_affected())).await;
    Ok(Json(CloseBatchResp { batch, count: r.rows_affected() as i64 }))
}

/// Devolve um pedido já enviado para o lote aberto.
async fn reopen_improvement(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<Json<Improvement>> {
    require_tab(&st, &u, &[6]).await?;
    let r = sqlx::query("UPDATE improvements SET batch = NULL, sent_at = NULL, updated_at = $2 WHERE id = $1")
        .bind(id)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(Json(load_improvement(&st, id).await?))
}

async fn delete_improvement(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<StatusCode> {
    require_tab(&st, &u, &[6]).await?;
    let r = sqlx::query("DELETE FROM improvements WHERE id = $1").bind(id).execute(&st.db).await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    audit::record(&st, Some(&u), "improvement_delete", &id.to_string(), "").await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize)]
struct ImpFileQuery {
    #[serde(default)]
    name: String,
}

/// Anexa um print (bytes da imagem no corpo; PNG, JPEG, GIF ou WebP).
async fn add_improvement_file(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(id): Path<Id>,
    Query(q): Query<ImpFileQuery>,
    body: axum::body::Bytes,
) -> AppResult<Json<Improvement>> {
    require_tab(&st, &u, &[6]).await?;
    if body.len() > IMP_FILE_MAX {
        return Err(AppError::BadRequest("print grande demais (máximo 6 MB)"));
    }
    let mime = if body.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        "image/png"
    } else if body.starts_with(&[0xFF, 0xD8]) {
        "image/jpeg"
    } else if body.starts_with(b"GIF8") {
        "image/gif"
    } else if body.len() > 12 && &body[0..4] == b"RIFF" && &body[8..12] == b"WEBP" {
        "image/webp"
    } else {
        return Err(AppError::BadRequest("formato inválido (use PNG, JPEG, GIF ou WebP)"));
    };
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM improvement_files WHERE improvement_id = $1")
        .bind(id)
        .fetch_one(&st.db)
        .await?;
    if n >= IMP_FILES_PER_ITEM {
        return Err(AppError::BadRequest("até 12 prints por pedido"));
    }
    let (exists,): (i64,) = sqlx::query_as("SELECT count(*) FROM improvements WHERE id = $1").bind(id).fetch_one(&st.db).await?;
    if exists == 0 {
        return Err(AppError::NotFound);
    }
    let name: String = q.name.chars().filter(|c| !matches!(c, '/' | '\\')).take(120).collect();
    let name = if name.trim().is_empty() { "print".to_string() } else { name };
    sqlx::query("INSERT INTO improvement_files (id, improvement_id, name, mime, data, created_at) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(st.ids.next())
        .bind(id)
        .bind(&name)
        .bind(mime)
        .bind(body.to_vec())
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    sqlx::query("UPDATE improvements SET updated_at = $2 WHERE id = $1").bind(id).bind(now_ms()).execute(&st.db).await?;
    Ok(Json(load_improvement(&st, id).await?))
}

async fn delete_improvement_file(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path((id, fid)): Path<(Id, Id)>,
) -> AppResult<StatusCode> {
    require_tab(&st, &u, &[6]).await?;
    let r = sqlx::query("DELETE FROM improvement_files WHERE id = $1 AND improvement_id = $2")
        .bind(fid)
        .bind(id)
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn get_improvement_file(State(st): State<AppState>, Auth(u): Auth, Path(fid): Path<Id>) -> AppResult<axum::response::Response> {
    require_tab(&st, &u, &[6]).await?;
    let r: Option<(String, Vec<u8>)> = sqlx::query_as("SELECT mime, data FROM improvement_files WHERE id = $1")
        .bind(fid)
        .fetch_optional(&st.db)
        .await?;
    match r {
        Some((mime, data)) => Ok((
            [(axum::http::header::CONTENT_TYPE, mime), (axum::http::header::CACHE_CONTROL, "private, max-age=3600".to_string())],
            data,
        )
            .into_response()),
        None => Err(AppError::NotFound),
    }
}
