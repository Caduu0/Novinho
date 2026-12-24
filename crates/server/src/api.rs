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
use crate::notify::Kind;

use crate::auth::{self, Auth};

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/health", get(health))
        .merge(crate::extras::router())
        .merge(crate::notify::router())
        .merge(crate::site::router())
        .merge(crate::improvements::router())
        .merge(crate::health::router())
        .merge(crate::backup::router())
        .merge(crate::look::router())
        .merge(crate::dm::router())
        .merge(crate::media::router())
        .merge(crate::mfa::router())
        .merge(crate::msgx::router())
        .merge(crate::sessions::router())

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
        .route("/admin/overview", get(admin_overview))
        .route("/admin/invites/{code}", axum::routing::delete(admin_revoke_invite))
        .route("/admin/users", get(list_users))
        .route("/admin/users/{username}", axum::routing::delete(delete_user).patch(admin_update_user))
        .route("/admin/users/{username}/role", put(set_role))
        .route("/admin/users/{username}/disabled", put(set_disabled))
        .route("/admin/users/{username}/activity", get(crate::activity::user_activity))
        .route("/admin/users/{username}/roles/{role_id}", put(assign_role).delete(unassign_role))
        .route("/admin/roles", get(list_roles).post(create_role))
        .route("/admin/roles/{id}", axum::routing::patch(update_role).delete(delete_role))
        .route("/me/permissions", get(my_perms))
        .route("/channels/{id}", axum::routing::patch(update_channel).delete(delete_channel))
        // Cada um gerencia a si mesmo.
        .route("/me", get(me).patch(update_me))
        .route("/me/password", put(change_password))
        .route("/invites/{code}/preview", get(invite_preview))
        .route("/auth/invite/check", post(invite_check))
        .route("/invite/{code}", get(invite_page))
        .route("/download", get(download_page))
        .route("/logo.svg", get(logo_svg))
        .route("/favicon.svg", get(favicon_svg))
        .route("/logo.png", get(logo_png))
        .route("/guilds", get(list_guilds))
        .route("/guilds/{id}", axum::routing::patch(rename_guild))
        .route(
            "/guilds/{id}/icon",
            get(get_guild_icon).put(put_guild_icon).delete(del_guild_icon).layer(axum::extract::DefaultBodyLimit::max(GUILD_GIF_MAX + 4096)),
        )
        .route(
            "/guilds/{id}/banner",
            get(get_guild_banner).put(put_guild_banner).delete(del_guild_banner).layer(axum::extract::DefaultBodyLimit::max(GUILD_GIF_MAX + 4096)),
        )
        .route("/guilds/{id}/channels", get(list_channels).post(create_channel))
        .route("/guilds/{id}/members", get(list_members))
        .route("/guilds/{id}/voice-states", get(voice_states))
        .route("/voice/state", put(set_voice_state))
        .route("/voice/move", post(voice_move))
        .route("/voice/mute", post(voice_mute))
        .route("/channels/{id}/move", put(move_channel))
        .route("/roles/base", get(base_roles))
        .route("/roles/all", get(public_roles))
        .route("/crown", get(get_crown).put(set_crown))
        .route("/admin/roles/order", put(reorder_roles))
        .route("/admin/roles/default", put(set_default_role))
        .route("/categories/{id}", axum::routing::delete(delete_category).patch(update_category))

        .route("/categories/{id}/move", put(move_category))
        .route("/guilds/{id}/categories", get(list_categories).post(create_category))
        .route("/channels/{id}/voice-token", post(voice_token))
        .route(
            "/channels/{id}/messages",
            get(list_messages).post(send_message),
        )
        .route("/channels/{id}/typing", post(typing))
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
    let r: Option<(Option<Vec<String>>,)> = sqlx::query_as("SELECT perms FROM base_roles WHERE role = $1")
        .bind(role.as_str())
        .fetch_optional(&st.db)
        .await?;
    Ok(match r {
        Some((Some(list),)) => list.iter().filter_map(|p| Perm::parse(p)).collect(),
        _ if role == Role::Owner => Perm::ALL.into_iter().collect(),
        _ => Perm::base(role).into_iter().collect(),
    })
}

/// Id da conta do Dono supremo (a primeira cadastrada; marcada no banco). 0 se ainda não existe.
/// Ela é intocável, mexe em todos e nunca perde permissão.
pub(crate) async fn supreme_id(st: &AppState) -> AppResult<Id> {
    static CACHE: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
    let c = CACHE.load(std::sync::atomic::Ordering::Relaxed);
    if c != 0 {
        return Ok(c);
    }
    let r: Option<(Id,)> = sqlx::query_as("SELECT id FROM users WHERE supreme").fetch_optional(&st.db).await?;
    let id = r.map(|x| x.0).unwrap_or(0);
    CACHE.store(id, std::sync::atomic::Ordering::Relaxed);
    Ok(id)
}

/// `u` é o Dono supremo? Vale pela conta (a primeira cadastrada), com ou sem o cargo Dono.
pub(crate) async fn is_supreme(st: &AppState, u: &User) -> AppResult<bool> {
    Ok(u.id == supreme_id(st).await?)
}

/// Cargos base que a pessoa tem: os marcados em `user_roles` (ids 1 Dono, 2 Admin, 3 Membro) mais o
/// do campo `role` quando é Dono ou Admin. Membro não é obrigatório: pode ficar sem nenhum.
pub(crate) async fn base_roles_of(st: &AppState, user_id: Id, main: Role) -> AppResult<Vec<Role>> {
    let rows: Vec<(i64,)> = sqlx::query_as("SELECT role_id FROM user_roles WHERE user_id = $1 AND role_id IN (1, 2, 3)")
        .bind(user_id)
        .fetch_all(&st.db)
        .await?;
    let mut out = Vec::new();
    if main != Role::Member {
        out.push(main);
    }
    for (id,) in rows {
        out.push(match id { 1 => Role::Owner, 2 => Role::Admin, _ => Role::Member });
    }
    out.sort_by_key(|r| match r { Role::Owner => 0, Role::Admin => 1, Role::Member => 2 });
    out.dedup();
    Ok(out)
}

pub(crate) async fn perms_of(st: &AppState, u: &User) -> AppResult<HashSet<Perm>> {
    if is_supreme(st, u).await? {
        return Ok(Perm::ALL.into_iter().collect()); // o Dono supremo nunca perde permissão
    }
    let mut set: HashSet<Perm> = HashSet::new();
    for r in base_roles_of(st, u.id, u.role).await? {
        set.extend(base_perm_set(st, r).await?);
    }
    let rows: Vec<(Vec<String>,)> = sqlx::query_as(
        "SELECT r.perms FROM roles r JOIN user_roles ur ON ur.role_id = r.id WHERE ur.user_id = $1",
    )
    .bind(u.id)
    .fetch_all(&st.db)
    .await?;
    for (ps,) in rows {
        set.extend(ps.iter().filter_map(|p| Perm::parse(p)));
    }
    // a escolha feita para a pessoa (aba DM) vale mais que o cargo
    let access: Option<(i16,)> = sqlx::query_as("SELECT dm_access FROM users WHERE id = $1").bind(u.id).fetch_optional(&st.db).await?;
    apply_dm_access(&mut set, access.map(|a| a.0).unwrap_or(0));
    Ok(set)
}

fn apply_dm_access(set: &mut HashSet<Perm>, mode: i16) {
    match mode {
        1 => {
            set.insert(Perm::DirectMessages);
        }
        2 => {
            set.remove(&Perm::DirectMessages);
        }
        _ => {}
    }
}

pub(crate) async fn require(st: &AppState, u: &User, p: Perm) -> AppResult<()> {
    if perms_of(st, u).await?.contains(&p) { Ok(()) } else { Err(AppError::Forbidden) }
}

/// Quem tem qualquer permissão administrativa pode ver contas e cargos (precisa deles para agir).
/// Painel aberto + uma das abas liberada para o cargo (0 Visão geral … 6 Melhorias).
/// Basta ter uma das abas listadas.
pub(crate) async fn require_tab(st: &AppState, u: &User, tabs: &[usize]) -> AppResult<()> {
    let perms = perms_of(st, u).await?;
    let ok = perms.contains(&Perm::AdminPanel) && tabs.iter().any(|t| Perm::tab(*t).map(|t| perms.contains(&t)).unwrap_or(false));
    if ok { Ok(()) } else { Err(AppError::Forbidden) }
}

pub(crate) async fn require_any_admin(st: &AppState, u: &User) -> AppResult<()> {
    // permissões "de uso" (apagar mensagens, banner animado) não dão acesso a contas e cargos
    let use_only = |p: Perm| {
        matches!(
            p,
            Perm::ManageMessages | Perm::AnimatedBanner | Perm::CustomBackground | Perm::IgnoreLimits | Perm::RequireTwoFactor | Perm::ReceiveAdminMail | Perm::DirectMessages | Perm::RemoteAccess | Perm::VipThemes | Perm::VipColors | Perm::VipCorners | Perm::VipFont | Perm::VipFrame | Perm::VipSounds | Perm::VipLayout
        ) || p.is_tab()
    };
    let admin = perms_of(st, u).await?.into_iter().any(|p| !use_only(p));

    if admin { Ok(()) } else { Err(AppError::Forbidden) }
}

/// E-mails das contas só para quem mexe em contas (quem só olha o painel não precisa deles).
fn sees_emails(perms: &HashSet<Perm>) -> bool {
    [Perm::EditUsers, Perm::DisableUsers, Perm::DeleteUsers].iter().any(|p| perms.contains(p))
}

/// `actor` pode mexer na conta `target`? Dono: qualquer uma. Os demais: só membros comuns que
/// não tenham mais poder que eles (evita tomar a conta de alguém mais forte).
pub(crate) async fn can_act_on(st: &AppState, actor: &User, target: &User) -> AppResult<bool> {
    // Dono supremo: só ele mexe nele mesmo e ele mexe em todos, estejam acima ou não.
    let sup = supreme_id(st).await?;
    if target.id == sup {
        return Ok(actor.id == sup);
    }
    if is_supreme(st, actor).await? {
        return Ok(true);
    }
    // hierarquia: só quem está acima (cargo mais alto numa posição menor) mexe na conta
    Ok(rank_of(st, actor.id).await? < rank_of(st, target.id).await?)
}

/// Posição do cargo mais alto da conta na hierarquia (0 = Dono; menor = mais poder). Considera o
/// cargo base e todos os cargos extras.
pub(crate) async fn rank_of(st: &AppState, user_id: Id) -> AppResult<i32> {
    let (rank,): (i32,) = sqlx::query_as(
        "SELECT LEAST( \
            COALESCE((SELECT min(b.position) FROM base_roles b WHERE b.role = u.role \
                OR (b.role = 'owner' AND EXISTS (SELECT 1 FROM user_roles x WHERE x.user_id = u.id AND x.role_id = 1)) \
                OR (b.role = 'admin' AND EXISTS (SELECT 1 FROM user_roles x WHERE x.user_id = u.id AND x.role_id = 2))), 1000000), \
            COALESCE((SELECT min(r.position) FROM user_roles ur JOIN roles r ON r.id = ur.role_id WHERE ur.user_id = u.id), 1000000)) \
         FROM users u WHERE u.id = $1",
    )
    .bind(user_id)
    .fetch_optional(&st.db)
    .await?
    .unwrap_or((1_000_000,));
    Ok(rank)
}

/// Id do cargo padrão do servidor (0 = nenhum). Quem entra, ou fica sem cargo, recebe este.
pub(crate) async fn default_role_id(st: &AppState) -> AppResult<Id> {
    let r: Option<(Id,)> = sqlx::query_as("SELECT default_role_id FROM guilds ORDER BY id LIMIT 1").fetch_optional(&st.db).await?;
    Ok(r.map(|x| x.0).unwrap_or(0))
}

/// Quem ficou sem nenhum cargo recebe o cargo padrão (o Dono supremo pode ficar sem nenhum).
async fn ensure_default_for_all(st: &AppState) -> AppResult<()> {
    let def = default_role_id(st).await?;
    if def == 0 {
        return Ok(());
    }
    sqlx::query(
        "INSERT INTO user_roles (user_id, role_id) SELECT u.id, $1 FROM users u \
         WHERE NOT u.supreme AND NOT EXISTS (SELECT 1 FROM user_roles x WHERE x.user_id = u.id) ON CONFLICT DO NOTHING",
    )
    .bind(def)
    .execute(&st.db)
    .await?;
    Ok(())
}

/// Posição de um cargo (base: ids 1-3; extra: id do cargo). `None` = não existe.
async fn role_position(st: &AppState, id: Id) -> AppResult<Option<i32>> {
    let r: Option<(i32,)> = match base_key(id) {
        Some(key) => sqlx::query_as("SELECT position FROM base_roles WHERE role = $1").bind(key).fetch_optional(&st.db).await?,
        None => sqlx::query_as("SELECT position FROM roles WHERE id = $1").bind(id).fetch_optional(&st.db).await?,
    };
    Ok(r.map(|x| x.0))
}

/// `actor` só mexe em cargos abaixo do seu mais alto (nunca no próprio nem acima).
async fn can_edit_role_pos(st: &AppState, actor: &User, role_id: Id) -> AppResult<bool> {
    let Some(pos) = role_position(st, role_id).await? else { return Err(AppError::NotFound) };
    if is_supreme(st, actor).await? {
        return Ok(true); // o Dono supremo edita todos os cargos, inclusive o Dono
    }
    Ok(rank_of(st, actor.id).await? < pos)
}

fn valid_username(s: &str) -> bool {
    (2..=32).contains(&s.chars().count())
        && s.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
}

/// Nome de pessoa, servidor, canal, categoria ou cargo: de 1 a 64 letras, em uma linha só (quebra
/// de linha falsificaria o registro, cuja 1ª linha é o resumo).
fn valid_name(s: &str) -> bool {
    let t = s.trim();
    !t.is_empty() && t.chars().count() <= 64 && !t.chars().any(char::is_control)
}

/// Já existe canal com este nome (sem ligar para maiúscula) na mesma categoria?
async fn channel_name_taken(st: &AppState, gid: Id, category: Option<Id>, name: &str, except: Option<Id>) -> AppResult<bool> {
    let (taken,): (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM channels c WHERE NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = c.id) AND guild_id = $1 AND category_id IS NOT DISTINCT FROM $2 \
         AND lower(name) = lower($3) AND ($4::bigint IS NULL OR id <> $4))",
    )
    .bind(gid)
    .bind(category)
    .bind(name.trim())
    .bind(except)
    .fetch_one(&st.db)
    .await?;
    Ok(taken)
}

/// Já existe categoria com este nome (sem ligar para maiúscula) neste servidor?
async fn category_name_taken(st: &AppState, gid: Id, name: &str, except: Option<Id>) -> AppResult<bool> {
    let (taken,): (bool,) = sqlx::query_as(
        "SELECT EXISTS(SELECT 1 FROM categories WHERE guild_id = $1 AND lower(name) = lower($2) \
         AND ($3::bigint IS NULL OR id <> $3))",
    )
    .bind(gid)
    .bind(name.trim())
    .bind(except)
    .fetch_one(&st.db)
    .await?;
    Ok(taken)
}

const DUP_CHANNEL: &str = "já existe um canal com esse nome nesta categoria";
const DUP_CATEGORY: &str = "já existe uma categoria com esse nome";

#[cfg(test)]
mod name_tests {
    use super::valid_name;

    #[test]
    fn names_are_one_line() {
        assert!(valid_name("Turma do Sofá 🎮"));
        assert!(!valid_name("x\n\nANTES\nforjado"));
        assert!(!valid_name("a\tb"));
        assert!(!valid_name("   "));
        assert!(!valid_name(&"a".repeat(65)));
    }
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
    let (uname,): (String,) = sqlx::query_as(
        "UPDATE users SET password_hash = $2, must_change_password = FALSE WHERE id = $1 RETURNING username",
    )
    .bind(uid)
    .bind(hash)
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(uid).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM mfa_tickets WHERE user_id = $1").bind(uid).execute(&mut *tx).await?;
    sqlx::query("DELETE FROM password_resets WHERE user_id = $1").bind(uid).execute(&mut *tx).await?;
    tx.commit().await?;
    audit::record(&st, None, "password_reset", &uname, "por e-mail").await;
    crate::notify::account(&st, uid, Kind::Security, "Sua senha foi redefinida",
 "A senha da sua conta foi redefinida pelo link enviado por e-mail. Se não foi você, fale com um administrador agora.").await;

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
         placeholder=\"Nova senha\" required>\
         <label style=\"display:block;margin-top:10px;font-size:14px;cursor:pointer\">\
         <input type=\"checkbox\" onchange=\"p.type=this.checked?'text':'password'\"> 👁 Mostrar a senha</label>\
         <button {btn}>Salvar</button></form><p id=\"m\"></p>\
         <script>f.onsubmit=async e=>{{e.preventDefault();const r=await fetch('/auth/reset',{{method:'POST',\
         headers:{{'content-type':'application/json'}},body:JSON.stringify({{token:f.dataset.t,password:p.value}})}});\
         if(r.ok){{m.textContent='Senha alterada! Já pode entrar no Novinho.';f.remove()}}\
         else{{m.textContent=(await r.json()).error||'Erro'}}}}</script>"
    ))
}

async fn register(
    State(st): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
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
    let inv: Option<(Option<String>, Option<i32>)> = sqlx::query_as(
        "UPDATE invites SET uses_left = uses_left - 1 \
         WHERE code = $1 AND uses_left > 0 AND revoked_at IS NULL \
           AND (expires_at IS NULL OR expires_at > $2) RETURNING email, account_hours",
    )
    .bind(&req.invite)
    .bind(now_ms())
    .fetch_optional(&mut *tx)
    .await?;
    let Some((inv_email, account_hours)) = inv else {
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
        "INSERT INTO users (id, username, display_name, password_hash, created_at, role, email, supreme) \
         VALUES ($1, $2, $2, $3, $4, \
                 CASE WHEN NOT EXISTS (SELECT 1 FROM users) THEN 'owner' ELSE 'member' END, $5, \
                 NOT EXISTS (SELECT 1 FROM users))",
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
    sqlx::query("INSERT INTO invite_uses (code, user_id, username, used_at) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
        .bind(&req.invite)
        .bind(id)
        .bind(&req.username)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
    if let Some(h) = account_hours {
        // convite temporário: a conta some depois de `h` horas, contadas daqui
        sqlx::query("UPDATE users SET expires_at = $2 WHERE id = $1 AND role = 'member'")
            .bind(id)
            .bind(now_ms() + h.clamp(1, 24) as i64 * 3_600_000)
            .execute(&mut *tx)
            .await?;
    }
    let (role,): (String,) = sqlx::query_as("SELECT role FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    // toda conta nova vira Membro na hora (a pessoa pode perder o cargo depois); a 1ª também é Dono
    if role == "owner" {
        sqlx::query("INSERT INTO user_roles (user_id, role_id) VALUES ($1, 1) ON CONFLICT DO NOTHING")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    // Servidor único: o 1º cadastro (o dono) o cria; todo mundo entra nele ao se cadastrar.
    let existing: Option<(i64,)> = sqlx::query_as("SELECT id FROM guilds LIMIT 1").fetch_optional(&mut *tx).await?;
    let gid = match existing {
        Some((g,)) => g,
        None => create_default_guild(&st, &mut tx, id).await?,
    };
    // toda conta nova recebe o cargo padrão do servidor (Membro, ou o que o dono escolheu)
    sqlx::query(
        "INSERT INTO user_roles (user_id, role_id) SELECT $1, default_role_id FROM guilds WHERE id = $2 AND default_role_id <> 0 \
         ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(gid)
    .execute(&mut *tx)
    .await?;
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
    st.publish(gid, Some(id), &Event::MemberJoin { guild_id: gid, user: user.clone() });
    audit::record(&st, Some(&user), "invite_use", &req.invite, "convite de conta").await;
    audit::record(&st, Some(&user), "register", &user.username, user.role.as_str()).await;
    let ip = client_ip(&headers, peer);
    // diz o cargo com que a pessoa entrou: o Dono (1ª conta) ou o cargo padrão do servidor, se houver
    let joined_as = match user.role {
        Role::Owner => Some(base_role_name(&st, Role::Owner).await),
        _ => all_role_defs(&st, false).await.ok().and_then(|l| l.into_iter().find(|r| r.is_default)).map(|r| r.name),
    };
    let with = joined_as.map(|name| format!(" (cargo {name})")).unwrap_or_default();
    crate::notify::admins(&st, user.id, "Nova conta criada", &format!("{} criou uma conta no Novinho{with}.", user.username)).await;
    // o 1º cadastro (o dono) e cargos que exigem 2FA ativam antes de entrar
    Ok(Json(crate::mfa::after_password(&st, user, req.remember, req.two_factor, &ip).await?))
}

/// IP de quem fez o pedido. Atrás do proxy (Traefik/Coolify, `TRUST_PROXY=1`) vale o último IP do
/// `X-Forwarded-For`, o único que o proxy escreve; sem proxy, o IP da conexão.
pub(crate) fn client_ip(headers: &axum::http::HeaderMap, peer: std::net::SocketAddr) -> String {
    if std::env::var("TRUST_PROXY").is_ok_and(|v| v == "1") {
        let fwd = headers
            .get("x-forwarded-for")
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit(',').next())
            .map(str::trim)
            .filter(|v| !v.is_empty());
        if let Some(ip) = fwd {
            return ip.to_string();
        }
    }
    peer.ip().to_string()
}

async fn login(
    State(st): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(req): Json<LoginReq>,
) -> AppResult<Json<AuthResp>> {
    // trava de força bruta: depois de várias senhas erradas, esse nome, vindo desse IP, espera
    let attempt = req.username.trim().to_lowercase();
    let ip = client_ip(&headers, peer);
    if st.logins.blocked(&attempt, &ip, now_ms()) {
        return Err(AppError::TooMany("muitas tentativas erradas; espere alguns minutos"));
    }
    let row: Option<(i64, String, String, String, String, bool)> = sqlx::query_as(
        "SELECT id, username, display_name, role, password_hash, disabled FROM users WHERE lower(username) = lower($1) OR lower(email) = lower($1) ORDER BY (lower(username) = lower($1)) DESC LIMIT 1",
    )
    .bind(req.username.trim())
    .fetch_optional(&st.db)
    .await?;
    let Some((id, username, display_name, role, hash, disabled)) = row else {
        st.logins.failed(&attempt, &ip, now_ms());
        audit::record(&st, None, "login_fail", &req.username, "usuário inexistente").await;

        return Err(AppError::Unauthorized);
    };
    if !auth::verify_password(req.password, hash).await {
        st.logins.failed(&attempt, &ip, now_ms());
        audit::record(&st, None, "login_fail", &req.username, "senha incorreta").await;
        if st.logins.blocked(&attempt, &ip, now_ms()) {
            crate::notify::account(&st, id, Kind::Status, "Muitas tentativas de senha errada",
                &format!("Alguém errou a senha da sua conta várias vezes seguidas (endereço {ip}). Esse endereço ficou bloqueado por alguns minutos. Se não foi você, fale com um administrador.")).await;
        }

        return Err(AppError::Unauthorized);
    }
    if disabled {
        audit::record(&st, None, "login_fail", &username, "conta desativada").await;
        return Err(AppError::Conflict("conta desativada, fale com um administrador"));
    }
    st.logins.succeeded(&attempt, &ip);
    let user = User { id, username, display_name, role: Role::parse(&role), avatar: None };
    Ok(Json(crate::mfa::after_password(&st, user, req.remember, req.two_factor, &ip).await?))
}

async fn me(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<MeResp>> {
    let (two_factor_enabled, must_change_password) = crate::mfa::flags(&st, u.id).await?;
    let two_factor_required = crate::mfa::required(&st, &u).await?;
    Ok(Json(MeResp { user: u, two_factor_enabled, two_factor_required, must_change_password }))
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
        // o nome novo aparece na hora para todos (app de PC e site), em tudo
        user_renamed(&st, &u).await;
        roles_changed(&st).await;
    }

    Ok(Json(u))
}

pub async fn password_hash_of(st: &AppState, id: Id) -> AppResult<String> {
    let (h,): (String,) = sqlx::query_as("SELECT password_hash FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&st.db)
        .await?;
    Ok(h)
}

async fn change_password(
    State(st): State<AppState>,
    Auth(u): Auth,
    headers: axum::http::HeaderMap,
    Json(req): Json<ChangePasswordReq>,
) -> AppResult<Json<Health>> {
    if req.new.chars().count() < 8 || req.new.len() > 256 {
        return Err(AppError::BadRequest("senha deve ter de 8 a 256 caracteres"));
    }
    if req.new == req.current {
        return Err(AppError::BadRequest("a senha nova precisa ser diferente da atual"));
    }
    let this_session = auth::token_hash(auth::bearer(&headers).ok_or(AppError::Unauthorized)?);
    if !auth::verify_password(req.current, password_hash_of(&st, u.id).await?).await {
        return Err(AppError::BadRequest("a senha atual está incorreta"));
    }
    let hash = auth::hash_password(req.new).await?;

    let mut tx = st.db.begin().await?;
    sqlx::query("UPDATE users SET password_hash = $2, must_change_password = FALSE WHERE id = $1")
        .bind(u.id)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    // Derruba as outras sessões; a de quem trocou continua.
    let closed = sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash <> $2")
        .bind(u.id)
        .bind(&this_session)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    sqlx::query("DELETE FROM mfa_tickets WHERE user_id = $1").bind(u.id).execute(&mut *tx).await?;
    tx.commit().await?;
    st.kick_other_sessions(u.id, this_session);
    if closed > 0 {
        crate::notify::account(&st, u.id, Kind::Info, "Saímos dos outros aparelhos",
            &format!("Ao trocar a senha, encerramos a sessão da sua conta em {closed} outro(s) aparelho(s). Neles será preciso entrar de novo.")).await;
    }
    audit::record(&st, Some(&u), "password_change", &u.username, "").await;
    crate::notify::account(&st, u.id, Kind::Security, "Sua senha foi alterada",
 "A senha da sua conta foi alterada. Se não foi você, use \"Esqueci a senha\" e fale com um administrador.").await;

    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

/// Apaga a conta. O histórico de mensagens fica (autor vira "removido").
pub(crate) async fn remove_user(st: &AppState, id: Id, role: Role) -> AppResult<()> {
    if id == supreme_id(st).await? {
        return Err(AppError::Conflict("a conta do Dono supremo não pode ser apagada"));
    }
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
    dms_changed(st).await;
    // a conta some da lista de membros de todos na hora
    roles_changed(st).await;
    Ok(())
}

// ---------- administração de contas ----------

pub(crate) async fn find_user(st: &AppState, username: &str) -> AppResult<User> {
    let r: Option<(i64, String, String, String)> = sqlx::query_as(
        "SELECT id, username, display_name, role FROM users WHERE lower(username) = lower($1)",
    )
    .bind(username)
    .fetch_optional(&st.db)
    .await?;
    r.map(|(id, username, display_name, role)| User { id, username, display_name, role: Role::parse(&role), avatar: None })
        .ok_or(AppError::NotFound)
}

/// Uma conta do painel: id, usuário, nome, cargo base, e-mail, desativada, cargos extras, 2FA ativo.
type AdminRow = (i64, String, String, String, Option<String>, bool, Vec<i64>, bool, String, i64, Option<i64>, i64, i64);

/// Colunas extras do perfil do painel: descrição, criação, último login, sessões e mensagens.
const ADMIN_EXTRA: &str = "u.bio, u.created_at, \
    (SELECT max(s.created_at) FROM sessions s WHERE s.user_id = u.id), \
    (SELECT count(*) FROM sessions s WHERE s.user_id = u.id AND (s.expires_at IS NULL OR s.expires_at > (extract(epoch from now()) * 1000)::bigint)), \
    (SELECT count(*) FROM messages m WHERE m.author_id = u.id AND NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = m.channel_id))";

/// Lista contas (com cargos e estado) para quem pode ver o painel.
async fn list_users(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<AdminUser>>> {
    require_any_admin(&st, &u).await?;
    let see_mail = sees_emails(&perms_of(&st, &u).await?);

    let rows: Vec<AdminRow> = sqlx::query_as(
        &format!("SELECT u.id, u.username, u.display_name, u.role, u.email, u.disabled, \
                COALESCE(array_agg(ur.role_id) FILTER (WHERE ur.role_id IS NOT NULL), '{{}}'), u.totp_enabled, {ADMIN_EXTRA} \
         FROM users u LEFT JOIN user_roles ur ON ur.user_id = u.id GROUP BY u.id ORDER BY u.id"),
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, username, display_name, role, email, disabled, roles, two_factor, bio, created_at, last_seen, sessions, messages)| AdminUser {
                two_factor,
                bio,
                created_at,
                last_seen,
                sessions,
                messages,
                // o próprio e-mail a pessoa sempre vê
                email: if see_mail || id == u.id { email } else { None },
                user: User { id, username, display_name, role: Role::parse(&role), avatar: None },

                roles,
                disabled,
            })
            .collect(),
    ))
}

async fn admin_user_by_id(st: &AppState, id: Id) -> AppResult<AdminUser> {
    let row: AdminRow = sqlx::query_as(
        &format!("SELECT u.id, u.username, u.display_name, u.role, u.email, u.disabled, \
                COALESCE(array_agg(ur.role_id) FILTER (WHERE ur.role_id IS NOT NULL), '{{}}'), u.totp_enabled, {ADMIN_EXTRA} \
         FROM users u LEFT JOIN user_roles ur ON ur.user_id = u.id WHERE u.id = $1 GROUP BY u.id"),
    )
    .bind(id)
    .fetch_one(&st.db)
    .await?;
    Ok(AdminUser {
        user: User { id: row.0, username: row.1, display_name: row.2, role: Role::parse(&row.3), avatar: None },
        email: row.4,
        roles: row.6,
        disabled: row.5,
        two_factor: row.7,
        bio: row.8,
        created_at: row.9,
        last_seen: row.10,
        sessions: row.11,
        messages: row.12,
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
    let new_display = match req.display_name.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(n) if valid_name(n) => Some(n.to_string()),
        Some(_) => return Err(AppError::BadRequest("apelido inválido")),
        None => None,
    };
    let new_bio = req.bio.as_deref().map(str::trim).map(str::to_string);
    if new_bio.as_ref().is_some_and(|b| b.chars().count() > crate::extras::BIO_MAX) {
        return Err(AppError::BadRequest("descrição grande demais"));
    }
    if new_name.is_none() && new_email.is_none() && new_display.is_none() && new_bio.is_none() {
        return Err(AppError::BadRequest("nada para alterar"));
    }
    let before = admin_user_by_id(&st, target.id).await?;
    let old_address = crate::notify::address_of(&st, target.id, Kind::Security).await;

    // O nome de exibição acompanha o usuário enquanto for igual a ele.

    let res = sqlx::query(
        "UPDATE users SET \
           display_name = COALESCE($4, CASE WHEN $2::text IS NOT NULL AND display_name = username THEN $2 ELSE display_name END), \
           username = COALESCE($2, username), email = COALESCE($3, email), bio = COALESCE($5, bio) WHERE id = $1",
    )
    .bind(target.id)
    .bind(&new_name)
    .bind(&new_email)
    .bind(&new_display)
    .bind(&new_bio)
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
        audit::changed("Apelido", &before.user.display_name, &out.user.display_name),
        audit::changed("Descrição", &before.bio, &out.bio),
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
        // nome, usuário ou descrição mudaram: todos os clientes recarregam a lista de membros
        if before.user.username != out.user.username || before.user.display_name != out.user.display_name {
            user_renamed(&st, &out.user).await;
        }
        roles_changed(&st).await;
        if target.id != u.id {
            let text = format!("Um administrador ({}) alterou a sua conta. {}", u.username, changes.join(". "));
            // trocou o e-mail: o endereço antigo também precisa saber
            let mail_changed = !old_mail.eq_ignore_ascii_case(&new_mail) && !new_mail.is_empty();
            if let Some(old) = old_address.filter(|o| !o.eq_ignore_ascii_case(&new_mail)) {
                crate::notify::send_to(&st, old, "Sua conta foi alterada", &text);
            }
            if mail_changed {
                // o endereço novo também precisa saber que agora é o da conta
                crate::notify::send_to(&st, new_mail.clone(), "Este e-mail agora é o da sua conta",
                    &format!("O e-mail da conta {} no Novinho passou a ser este. {}", out.user.username, text));
            } else {
                crate::notify::account(&st, target.id, Kind::Security, "Sua conta foi alterada", &text).await;
            }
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
    let address = crate::notify::address_of(&st, target.id, Kind::Security).await;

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
    /// Subaba: "admin" ou "activity" (ausente = todos).
    category: Option<String>,
}

async fn list_logs(
    State(st): State<AppState>,
    Auth(u): Auth,
    Query(q): Query<LogsQuery>,
) -> AppResult<Json<Vec<AuditEntry>>> {
    require(&st, &u, Perm::ViewLogs).await?;
    let rows: Vec<(i64, i64, String, String, String, String)> = sqlx::query_as(
        "SELECT id, ts, actor_name, action, target, detail FROM audit_log          WHERE ($1::text[] IS NULL OR action = ANY($1))            AND ($2::text IS NULL OR position($2 in regexp_replace(translate(lower(actor_name), 'áàâãäéèêëíìîïóòôõöúùûüç', 'aaaaaeeeeiiiiooooouuuuc'), '[^a-z0-9]', '', 'g')) > 0                 OR position($2 in regexp_replace(translate(lower(target), 'áàâãäéèêëíìîïóòôõöúùûüç', 'aaaaaeeeeiiiiooooouuuuc'), '[^a-z0-9]', '', 'g')) > 0)            AND ($3::bigint IS NULL OR id < $3)            AND ($5::boolean IS NULL OR (action = ANY($6)) = $5)          ORDER BY id DESC LIMIT $4",
    )
    // várias ações separadas por vírgula (o app traduz o nome da tela para os códigos)
    .bind(q.action.filter(|s| !s.trim().is_empty()).map(|s| s.split(',').map(|a| a.trim().to_string()).collect::<Vec<_>>()))
    // pessoa: sem maiúsculas, acentos, pontos ou espaços ("Eduardo teste" acha eduardo.teste)
    .bind(q.actor.map(|s| search_key(&s)).filter(|s| !s.is_empty()))
    .bind(q.before)
    .bind(q.limit.unwrap_or(50).clamp(1, 200))
    .bind(match q.category.as_deref() {
        Some("activity") => Some(true),
        Some("admin") => Some(false),
        _ => None,
    })
    .bind(ACTIVITY_ACTIONS.map(String::from).to_vec())
    .fetch_all(&st.db)
    .await?;
    // o código de um convite vale uma conta: só aparece para quem já pode criar convites
    let mine = perms_of(&st, &u).await?;
    let see_codes = mine.contains(&Perm::CreateInvites);
    let see_mail = sees_emails(&mine);

    Ok(Json(
        rows.into_iter()
            .map(|(id, ts, actor_name, action, target, detail)| {
                let target = if !see_codes && action.starts_with("invite_") { audit::mask_code(&target) } else { target };
                let (target, detail) =
                    if see_mail { (target, detail) } else { (audit::redact_emails(&target), audit::redact_emails(&detail)) };
                AuditEntry { id, ts, actor_name, action, target, detail }
            })
            .collect(),
    ))
}

// ---------- painel admin ----------

async fn admin_overview(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Overview>> {
    require_tab(&st, &u, &[0]).await?;
    let (users, channels, messages): (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM users), (SELECT count(*) FROM channels) - (SELECT count(*) FROM dm_threads), \
         (SELECT count(*) FROM messages m WHERE NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = m.channel_id))",
    )
    .fetch_one(&st.db)
    .await?;
    let (invites,): (i64,) = sqlx::query_as("SELECT count(*) FROM invites WHERE uses_left > 0 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > $1)")
        .bind(now_ms())
        .fetch_one(&st.db)
        .await?;
    Ok(Json(Overview { users, channels, messages, online: st.presence.online_ids().len() as i64, invites }))
}

#[derive(Deserialize)]
struct InviteQuery {
    /// `true` = os que já não valem (usados, apagados ou vencidos).
    #[serde(default)]
    closed: bool,
}

async fn admin_invites(State(st): State<AppState>, Auth(u): Auth, Query(q): Query<InviteQuery>) -> AppResult<Json<Vec<AdminInvite>>> {
    require_tab(&st, &u, &[2]).await?;
    // só quem cria (copia o link) ou revoga precisa do código inteiro; o de um encerrado não abre nada
    let mine = perms_of(&st, &u).await?;
    let full_codes = mine.contains(&Perm::CreateInvites) || mine.contains(&Perm::RevokeInvites);

    let active = "i.uses_left > 0 AND i.revoked_at IS NULL AND (i.expires_at IS NULL OR i.expires_at > $1)";
    let filter = if q.closed { format!("NOT ({active})") } else { active.to_string() };
    type Row = (String, Option<String>, Option<String>, i32, i64, Option<String>, Option<i64>, Option<i32>, Option<i32>, Option<String>, Option<i64>);
    let rows: Vec<Row> = sqlx::query_as(&format!(
        "SELECT i.code, coalesce(c.display_name, c.username), c.username, i.uses_left, i.created_at, i.email, i.expires_at, i.max_uses, \
                i.account_hours, i.revoked_by, i.revoked_at \
         FROM invites i LEFT JOIN users c ON c.id = i.created_by \
         WHERE {filter} ORDER BY i.created_at DESC LIMIT 500"
    ))
    .bind(now_ms())
    .fetch_all(&st.db)
    .await?;
    let codes: Vec<String> = rows.iter().map(|r| r.0.clone()).collect();
    let mut used: std::collections::HashMap<String, Vec<InviteUse>> = Default::default();
    let uses: Vec<(String, String, Option<String>, i64)> = sqlx::query_as(
        "SELECT iu.code, iu.username, u.display_name, iu.used_at FROM invite_uses iu \
         LEFT JOIN users u ON u.id = iu.user_id WHERE iu.code = ANY($1) ORDER BY iu.used_at",
    )
    .bind(&codes)
    .fetch_all(&st.db)
    .await?;
    for (code, username, display, at) in uses {
        used.entry(code).or_default().push(InviteUse { name: display.unwrap_or_else(|| username.clone()), username, at });
    }
    Ok(Json(
        rows.into_iter()
            .map(|(code, by, by_user, uses_left, created_at, email, expires_at, max_uses, account_hours, revoked_by, revoked_at)| AdminInvite {
                max_uses: max_uses.unwrap_or(uses_left),
                used_by: used.remove(&code).unwrap_or_default(),
                code: if full_codes { code } else { audit::mask_code(&code) },
                created_by_name: by.unwrap_or_else(|| "removido".into()),
                created_by_username: by_user,
                uses_left,
                created_at,
                email,
                expires_at,
                account_hours,
                revoked_by,
                revoked_at,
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
        sqlx::query_as(
            "UPDATE invites SET revoked_at = $2, revoked_by = $3 WHERE code = $1 AND uses_left > 0 AND revoked_at IS NULL \
             RETURNING uses_left, max_uses, email",
        )
            .bind(&code)
            .bind(now_ms())
            .bind(&u.username)
            .fetch_optional(&st.db)
            .await?;
    let Some((left, max, email)) = r else { return Err(AppError::NotFound) };
    let para = email.unwrap_or_else(|| "qualquer pessoa".into());
    let detail = format!("Era para {para}\n\nANTES\nPara: {para}\nUsos restantes: {left} de {}", max.unwrap_or(left));
    audit::record(&st, Some(&u), "invite_revoke", &code, &detail).await;
    // quem está com o painel aberto (app de PC ou site) vê o convite sair na hora
    roles_changed(&st).await;

    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

// ---------- invites ----------

/// Nome do servidor único (antes de existir o primeiro cadastro, "Novinho").
async fn server_name(st: &AppState) -> AppResult<String> {
    let r: Option<(String,)> = sqlx::query_as("SELECT name FROM guilds LIMIT 1").fetch_optional(&st.db).await?;
    Ok(r.map(|(n,)| n).unwrap_or_else(|| "Novinho".into()))
}

/// E-mail ao qual um convite ainda válido está preso (`Some(None)` = universal; `None` = inválido).
async fn invite_info(st: &AppState, code: &str) -> AppResult<Option<(Option<String>, Option<String>)>> {
    // quem criou o convite aparece no cadastro ("Eduardo te convidou")
    let r: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT i.email, COALESCE(NULLIF(u.display_name, ''), u.username) FROM invites i LEFT JOIN users u ON u.id = i.created_by \
         WHERE i.code = $1 AND i.uses_left > 0 AND i.revoked_at IS NULL AND (i.expires_at IS NULL OR i.expires_at > $2)",
    )
    .bind(code)
    .bind(now_ms())
    .fetch_optional(&st.db)
    .await?;
    Ok(r)
}

/// Confere o código de convite sem gastar o uso. Limite por IP contra quem tenta adivinhar códigos:
/// cada consulta conta, e acertar zera a contagem (10 consultas a cada 10 minutos por IP).
async fn check_invite(st: &AppState, headers: &axum::http::HeaderMap, peer: std::net::SocketAddr, code: &str) -> AppResult<InvitePreview> {
    let key = format!("invite:{}", client_ip(headers, peer));
    if !st.logins.key_attempt(&key, now_ms()) {
        return Err(AppError::TooMany("muitas tentativas de convite; espere alguns minutos"));
    }
    if code.len() > 64 {
        return Err(AppError::NotFound);
    }
    match invite_info(st, code).await? {
        Some((email, inviter)) => {
            st.logins.key_succeeded(&key);
            Ok(InvitePreview { server_name: server_name(st).await?, email, inviter })
        }
        None => Err(AppError::NotFound),
    }
}

/// Público (sem login): o app mostra isto no modal "Aceitar convite".
async fn invite_preview(
    State(st): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Path(code): Path<String>,
) -> AppResult<Json<InvitePreview>> {
    Ok(Json(check_invite(&st, &headers, peer, &code).await?))
}

/// Etapa 1 do cadastro no navegador (POST para o código não ficar em endereço/registro de acesso).
async fn invite_check(
    State(st): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(req): Json<InviteCheckReq>,
) -> AppResult<Json<InvitePreview>> {
    Ok(Json(check_invite(&st, &headers, peer, req.code.trim()).await?))
}

pub(crate) fn esc(s: &str) -> String {

    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

const LOGO_SVG: &[u8] = include_bytes!("../../../assets/logo.svg");
/// Desenho próprio para tamanhos pequenos (aba do navegador).
const FAVICON_SVG: &[u8] = include_bytes!("../../../assets/favicon.svg");
const LOGO_PNG: &[u8] = include_bytes!("../../../assets/logo-256.png");

async fn logo_svg() -> impl IntoResponse {
    ([("content-type", "image/svg+xml"), ("cache-control", "public, max-age=86400")], LOGO_SVG)
}

async fn favicon_svg() -> impl IntoResponse {
    ([("content-type", "image/svg+xml"), ("cache-control", "public, max-age=86400")], FAVICON_SVG)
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
         img.logo{{width:72px;height:72px;margin-bottom:16px}}\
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
         <td><img src=\"{base}/logo.png\" width=\"40\" height=\"40\" alt=\"\" style=\"display:block\"></td>\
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
                     <a class=\"l\" href=\"/download\">Ainda não tem o app? Baixar</a>{web}",
                    web = crate::webapp::invite_link(&safe_code),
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
         <p><a class=\"l\" href=\"https://github.com/Caduu0/Novinho-Releases/releases/download/android/Novinho.apk\">Baixar para Android (versão de teste)</a></p>\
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
    // Convite temporário: horas de vida da conta criada (1..=24).
    account_hours: Option<i32>,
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
        "INSERT INTO invites (code, created_by, uses_left, max_uses, created_at, expires_at, email, account_hours) \
         VALUES ($1,$2,$3,$3,$4,$5,$6,$7)",
    )
    .bind(&code)
    .bind(creator.id)
    .bind(uses)
    .bind(now)
    .bind(expires_at)
    .bind(email)
    .bind(account_hours)
    .execute(&st.db)
    .await?;
    let resumo = match email {
        Some(e) => format!("único para {e}"),
        None => "universal".to_string(),
    };
    let validade = expires_at.map(|t| format!("{} dia(s)", (t - now) / 86_400_000)).unwrap_or_else(|| "nunca expira".into());
    let temp = account_hours.map(|h| format!("\nConta dura: {h} hora(s)")).unwrap_or_default();
    audit::record(st, Some(creator), "invite_create", &code, &format!("{resumo}\n\nUsos: {uses}\nValidade: {validade}{temp}")).await;

    roles_changed(st).await;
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
        let hours = match req.account_hours {
            Some(h) if (1..=24).contains(&h) => Some(h),
            Some(_) => return Err(AppError::BadRequest("a conta temporária dura de 1 a 24 horas")),
            None => None,
        };
        return Ok(Json(insert_invite(&st, &u, req.uses, req.days, None, hours).await?));
    };
    let taken: Option<(i32,)> = sqlx::query_as("SELECT 1 FROM users WHERE lower(email) = $1")
        .bind(&email)
        .fetch_optional(&st.db)
        .await?;
    if taken.is_some() {
        return Err(AppError::Conflict("já existe uma conta com este e-mail"));
    }
    let days = req.days.unwrap_or(7).clamp(1, 365);
    let mut resp = insert_invite(&st, &u, None, None, Some((&email, days)), None).await?;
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
            let subject = format!("{quem} convidou você para o {server}");
            match tokio::time::timeout(crate::mfa::MAIL_TIMEOUT, m.send_html(&email, &subject, text, html)).await {
                Ok(Ok(())) => resp.emailed = true,
                Ok(Err(e)) => eprintln!("falha ao enviar convite por e-mail: {e}"),
                Err(_) => eprintln!("falha ao enviar convite por e-mail: o servidor de e-mail não respondeu a tempo"),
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
    let mut target = find_user(&st, &username).await?;
    if target.id == supreme_id(&st).await? {
        return Err(AppError::Forbidden); // o Dono supremo é fixo no cargo Dono
    }
    if !is_supreme(&st, &u).await? {
        // quem não é o Dono supremo precisa de "gerenciar cargos" e só mexe em quem e em cargos abaixo do seu mais alto
        let mine = perms_of(&st, &u).await?;
        let new_id = match req.role { Role::Owner => 1, Role::Admin => 2, Role::Member => 3 };
        if !mine.contains(&Perm::ManageRoles)
            || target.id == u.id
            || !can_act_on(&st, &u, &target).await?
            || !can_edit_role_pos(&st, &u, new_id).await?
        {
            return Err(AppError::Forbidden);
        }
    }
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
    // escolher um cargo base por aqui troca todos os cargos base da pessoa por esse
    sqlx::query("DELETE FROM user_roles WHERE user_id = $1 AND role_id IN (1, 2)").bind(target.id).execute(&st.db).await?;
    match req.role {
        Role::Owner => { sqlx::query("INSERT INTO user_roles (user_id, role_id) VALUES ($1, 1)").bind(target.id).execute(&st.db).await?; }
        Role::Admin => { sqlx::query("INSERT INTO user_roles (user_id, role_id) VALUES ($1, 2)").bind(target.id).execute(&st.db).await?; }
        Role::Member => {}
    }
    let (old_role, new_role) = (base_role_name(&st, target.role).await, base_role_name(&st, req.role).await);
    target.role = req.role;
    let detail = format!("{old_role} → {new_role}\n\nANTES\nCargo: {old_role}\n\nDEPOIS\nCargo: {new_role}");
    if old_role != new_role {
        audit::record(&st, Some(&u), "role_change", &target.username, &detail).await;
    }

    roles_changed(&st).await;
    Ok(Json(target))
}

// ---------- guilds / channels ----------

async fn list_guilds(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<Guild>>> {
    let rows: Vec<(i64, String, i64, i64, i64)> = sqlx::query_as(
        "SELECT g.id, g.name, g.owner_id, g.icon_at, g.banner_at FROM guilds g \
         JOIN guild_members m ON m.guild_id = g.id WHERE m.user_id = $1 ORDER BY g.id",
    )
    .bind(u.id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, name, owner_id, icon_at, banner_at)| Guild { id, name, owner_id, icon_at, banner_at })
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
/// Foto do servidor: PNG, JPEG ou SVG (convertido para PNG), até 2 MB.
const GUILD_ICON_MAX: usize = 2 * 1024 * 1024;
const GUILD_GIF_MAX: usize = 4 * 1024 * 1024;

/// Dono sempre pode; os demais precisam do cargo com "Editar servidor".
async fn save_guild_icon(st: &AppState, u: &User, gid: Id, data: Option<axum::body::Bytes>) -> AppResult<Json<Guild>> {
    save_guild_image(st, u, gid, data, false).await
}

/// Foto (`banner` = false) ou capa (`banner` = true) do servidor: mesma permissão e mesmos formatos.
async fn save_guild_image(st: &AppState, u: &User, gid: Id, data: Option<axum::body::Bytes>, banner: bool) -> AppResult<Json<Guild>> {
    require(st, u, Perm::EditServer).await?;
    require_member(st, gid, u.id).await?;
    let mut data = data;
    if let Some(b) = &data {
        let gif = b.starts_with(b"GIF8");
        if b.len() > if gif { GUILD_GIF_MAX } else { GUILD_ICON_MAX } {
            return Err(AppError::BadRequest(if gif { "GIF grande demais (até 4 MB)" } else { "imagem grande demais (até 2 MB)" }));
        }
        if gif {
            // GIF animado fica como veio (sem converter em imagem parada)
        } else if is_svg(b) {
            // SVG vira PNG aqui no servidor: nada do arquivo (scripts, links, eventos) chega a quem vê,
            // e o app de PC mostra igual ao site
            let src = b.to_vec();
            let size = if banner { 1200 } else { 512 };
            let png = tokio::task::spawn_blocking(move || svg_to_png(&src, size)).await.ok().flatten();
            data = Some(png.ok_or(AppError::BadRequest("não consegui ler esse SVG"))?.into());
        } else if !(b.starts_with(&[0x89, b'P', b'N', b'G']) || b.starts_with(&[0xFF, 0xD8])) {
            return Err(AppError::BadRequest("formato inválido (use PNG, JPEG, GIF ou SVG)"));
        }
    }
    let had = data.is_some();
    let at = if had { now_ms() } else { 0 };
    let sql = if banner {
        "UPDATE guilds SET banner_img = $2, banner_at = $3 WHERE id = $1 RETURNING id, name, owner_id, icon_at, banner_at"
    } else {
        "UPDATE guilds SET icon_img = $2, icon_at = $3 WHERE id = $1 RETURNING id, name, owner_id, icon_at, banner_at"
    };
    let r: Option<(i64, String, i64, i64, i64)> = sqlx::query_as(sql)
        .bind(gid)
        .bind(data.map(|b| b.to_vec()))
        .bind(at)
        .fetch_optional(&st.db)
        .await?;
    let Some((id, name, owner_id, icon_at, banner_at)) = r else { return Err(AppError::NotFound) };
    let g = Guild { id, name, owner_id, icon_at, banner_at };
    let what = match (banner, had) {
        (false, true) => "Trocou a foto do servidor",
        (false, false) => "Removeu a foto do servidor",
        (true, true) => "Trocou a capa do servidor",
        (true, false) => "Removeu a capa do servidor",
    };
    audit::record(st, Some(u), if banner { "guild_banner" } else { "guild_icon" }, &g.name, what).await;
    st.publish(gid, None, &Event::GuildUpdate(g.clone()));
    Ok(Json(g))
}

async fn put_guild_icon(State(st): State<AppState>, Auth(u): Auth, Path(gid): Path<Id>, body: axum::body::Bytes) -> AppResult<Json<Guild>> {
    save_guild_icon(&st, &u, gid, Some(body)).await
}

async fn del_guild_icon(State(st): State<AppState>, Auth(u): Auth, Path(gid): Path<Id>) -> AppResult<Json<Guild>> {
    save_guild_icon(&st, &u, gid, None).await
}

async fn get_guild_icon(State(st): State<AppState>, Auth(u): Auth, Path(gid): Path<Id>) -> AppResult<axum::response::Response> {
    require_member(&st, gid, u.id).await?;
    let r: Option<(Option<Vec<u8>>,)> = sqlx::query_as("SELECT icon_img FROM guilds WHERE id = $1").bind(gid).fetch_optional(&st.db).await?;
    match r {
        Some((Some(b),)) => {
            let ct = if b.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png" } else if b.starts_with(b"GIF8") { "image/gif" } else { "image/jpeg" };
            Ok(([("content-type", ct), ("cache-control", "no-cache")], b).into_response())
        }
        _ => Err(AppError::NotFound),
    }
}

async fn put_guild_banner(State(st): State<AppState>, Auth(u): Auth, Path(gid): Path<Id>, body: axum::body::Bytes) -> AppResult<Json<Guild>> {
    save_guild_image(&st, &u, gid, Some(body), true).await
}

async fn del_guild_banner(State(st): State<AppState>, Auth(u): Auth, Path(gid): Path<Id>) -> AppResult<Json<Guild>> {
    save_guild_image(&st, &u, gid, None, true).await
}

async fn get_guild_banner(State(st): State<AppState>, Auth(u): Auth, Path(gid): Path<Id>) -> AppResult<axum::response::Response> {
    require_member(&st, gid, u.id).await?;
    let r: Option<(Option<Vec<u8>>,)> = sqlx::query_as("SELECT banner_img FROM guilds WHERE id = $1").bind(gid).fetch_optional(&st.db).await?;
    match r {
        Some((Some(b),)) => {
            let ct = if b.starts_with(&[0x89, b'P', b'N', b'G']) { "image/png" } else if b.starts_with(b"GIF8") { "image/gif" } else { "image/jpeg" };
            Ok(([("content-type", ct), ("cache-control", "no-cache")], b).into_response())
        }
        _ => Err(AppError::NotFound),
    }
}

async fn rename_guild(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(gid): Path<Id>,
    Json(req): Json<RenameGuildReq>,
) -> AppResult<Json<Guild>> {
    require(&st, &u, Perm::EditServer).await?;
    require_member(&st, gid, u.id).await?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let old_name = server_name(&st).await?;
    let r: Option<(i64, String, i64, i64, i64)> =
        sqlx::query_as("UPDATE guilds SET name = $2 WHERE id = $1 RETURNING id, name, owner_id, icon_at, banner_at")

            .bind(gid)
            .bind(req.name.trim())
            .fetch_optional(&st.db)
            .await?;
    let Some((id, name, owner_id, icon_at, banner_at)) = r else { return Err(AppError::NotFound) };
    let g = Guild { id, name, owner_id, icon_at, banner_at };
    if old_name != g.name {
        audit::record(&st, Some(&u), "guild_rename", &g.name, &format!("Nome: {old_name} → {}", g.name)).await;
    }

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
    let rows: Vec<(i64, String, String, Option<i64>, i32, Option<i64>)> = sqlx::query_as(
        "SELECT c.id, c.name, c.kind, c.category_id, c.position, \
         (SELECT max(m.id) FROM messages m WHERE m.channel_id = c.id) \
         FROM channels c WHERE c.guild_id = $1 AND NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = c.id) \
         ORDER BY c.position, c.id",
    )
    .bind(gid)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(
        rows.into_iter()
            .filter(|(id, _, _, category_id, _, _)| access.can_view(*id, *category_id))
            .filter_map(|(id, name, kind, category_id, position, last_message_id)| {
                let restricted = access.restricted(id, category_id);
                ChannelKind::parse(&kind)
                    .map(|kind| Channel { id, guild_id: gid, name, kind, category_id, position, restricted, last_message_id })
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
    if category_name_taken(&st, gid, &req.name, None).await? {
        return Err(AppError::Conflict(DUP_CATEGORY));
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
    if channel_name_taken(&st, gid, req.category_id, &req.name, None).await? {
        return Err(AppError::Conflict(DUP_CHANNEL));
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
        restricted: false,
        last_message_id: None,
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
    let rows: Vec<(i64, String, String, String, bool, i64)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.role, u.disabled, u.created_at FROM users u          JOIN guild_members m ON m.user_id = u.id WHERE m.guild_id = $1 ORDER BY u.id",
    )
    .bind(gid)
    .fetch_all(&st.db)
    .await?;
    let online = st.presence.online_ids();
    let extra: Vec<(i64, i64)> = sqlx::query_as("SELECT user_id, role_id FROM user_roles").fetch_all(&st.db).await?;
    Ok(Json(
        rows.into_iter()
            .map(|(id, username, display_name, role, disabled, joined_at)| {
                // só os cargos que a pessoa tem de verdade (Membro não é obrigatório; o Dono supremo
                // pode ficar sem o cargo Dono e continua com o campo `role` = Dono)
                let mut roles: Vec<i64> = extra.iter().filter(|(uid, _)| *uid == id).map(|(_, rid)| *rid).collect();
                roles.sort_unstable();
                roles.dedup();
                MemberInfo {
                    platform: if online.contains(&id) { st.presence.platform_of(id) } else { String::new() },
                    online: online.contains(&id),
                    user: User { id, username, display_name, role: Role::parse(&role), avatar: None },
                    roles,
                    disabled,
                    joined_at,
                }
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
                    VoiceState { channel_id, user: user.clone(), forced_mic, forced_deaf, status: st.presence.status_of(uid), since: st.presence.stay_of(uid) }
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
    let r: Option<(String,)> = sqlx::query_as(
        "SELECT CASE WHEN EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = c.id) THEN 'Mensagem direta' ELSE name END \
         FROM channels c WHERE id = $1",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await
    .ok()
    .flatten();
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
    let status_changed = match (req.channel_id, req.status) {
        (Some(_), Some(s)) => st.presence.set_status(u.id, s),
        _ => false,
    };
    if prev == req.channel_id {
        // mesmo canal, mas mudou mudo / quem assiste: todos que veem o canal ficam sabendo
        if let (true, Some(gid), Some(cid)) = (status_changed, new_guild, req.channel_id) {
            let status = st.presence.status_of(u.id);
            crate::extras::publish_channel(&st, gid, cid, &Event::VoiceUpdate { guild_id: gid, channel_id: Some(cid), user: u, status }).await;
        }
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
                st.publish(pg, None, &Event::VoiceUpdate { guild_id: pg, channel_id: None, user: u.clone(), status: Default::default() });
            }
        }
    }
    if let (Some(gid), Some(cid)) = (new_guild, req.channel_id) {
        let still_muted = st.presence.forced_of(u.id) != (false, false);
        let status = st.presence.status_of(u.id);
        crate::extras::publish_channel(&st, gid, cid, &Event::VoiceUpdate { guild_id: gid, channel_id: Some(cid), user: u, status }).await;
        // voltou ainda mutado por moderador: todos buscam a lista e voltam a silenciar
        if still_muted {
            st.publish(gid, None, &Event::LayoutChanged { guild_id: gid });
        }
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
    let token = livekit_token(&lk, &cid.to_string(), u.id, &u.display_name)?;
    let (forced_mic, forced_deaf) = st.presence.forced_of(u.id);
    Ok(Json(VoiceTokenResp { url: lk.url.clone(), token, forced_mic, forced_deaf }))
}

/// Chave (JWT HS256) para entrar numa sala do LiveKit.
pub(crate) fn livekit_token(lk: &crate::app::LiveKitCfg, room: &str, user: Id, name: &str) -> AppResult<String> {
    let now = now_ms() / 1000;
    let claims = LkClaims {
        iss: lk.api_key.clone(),
        sub: user.to_string(),
        name: name.to_string(),
        nbf: now,
        exp: now + 6 * 3600,
        video: LkVideoGrant { room: room.to_string(), room_join: true, can_publish: true, can_subscribe: true, can_update_own_metadata: true },
    };
    jsonwebtoken::encode(&jsonwebtoken::Header::default(), &claims, &jsonwebtoken::EncodingKey::from_secret(lk.api_secret.as_bytes()))
        .map_err(|e| AppError::Internal(e.to_string()))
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
            attachment: None,
            attachments: Vec::new(),
            reply_to: None,
            reactions: Vec::new(),
            pinned: false,
        })
        .collect();
    out.reverse(); // cronológico
    crate::media::load_attachments(&st, &mut out).await?;
    crate::msgx::fill(&st, &mut out).await?;
    Ok(Json(out))
}

/// "Estou escrevendo": só avisa quem vê o canal, nada é guardado.
async fn typing(State(st): State<AppState>, Auth(u): Auth, Path(cid): Path<Id>) -> AppResult<StatusCode> {
    let gid = channel_guild(&st, cid, u.id).await?;
    crate::extras::require_view(&st, &u, cid).await?;
    crate::dm::require_unblocked(&st, cid).await?;
    crate::extras::publish_channel(&st, gid, cid, &Event::Typing { channel_id: cid, user: u }).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn send_message(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    Json(req): Json<SendMessageReq>,
) -> AppResult<Json<Message>> {
    let gid = channel_guild(&st, cid, u.id).await?;
    crate::extras::require_view(&st, &u, cid).await?;
    crate::dm::require_unblocked(&st, cid).await?;
    let content = req.content.trim();
    if content.is_empty() || content.chars().count() > 4000 {
        return Err(AppError::BadRequest("mensagem vazia ou maior que 4000 caracteres"));
    }
    let mut msg = Message {
        id: st.ids.next(),
        channel_id: cid,
        guild_id: gid,
        author: u,
        content: content.to_string(),
        created_at: now_ms(),
        edited: false,
        attachment: None,
        attachments: Vec::new(),
        reply_to: None,
        reactions: Vec::new(),
        pinned: false,
    };
    // responder: a mensagem original precisa ser deste canal
    if let Some(rid) = req.reply_to {
        let ok: Option<(i32,)> =
            sqlx::query_as("SELECT 1 FROM messages WHERE id = $1 AND channel_id = $2").bind(rid).bind(cid).fetch_optional(&st.db).await?;
        if ok.is_none() {
            return Err(AppError::BadRequest("a mensagem respondida não existe mais"));
        }
    }
    sqlx::query("INSERT INTO messages (id, channel_id, author_id, content, created_at, reply_to) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(msg.id)
        .bind(cid)
        .bind(msg.author.id)
        .bind(&msg.content)
        .bind(msg.created_at)
        .bind(req.reply_to)
        .execute(&st.db)
        .await?;
    if req.reply_to.is_some() {
        let mut one = [msg.clone()];
        crate::msgx::fill(&st, &mut one).await?;
        let [filled] = one;
        msg = filled;
    }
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
    // "ai_agents" saiu na 0.8.7, mas pode estar gravada em cargos antigos: é ignorada
    list.iter().filter(|p| *p != "ai_agents").map(|p| Perm::parse(p).ok_or(AppError::BadRequest("permissão desconhecida"))).collect()
}

pub(crate) fn valid_color(c: &str) -> bool {
    c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit())
}

fn role_def(id: Id, name: String, color: String, perms: Vec<String>) -> RoleDef {
    RoleDef { id, name, color, perms, members: 0, base: String::new(), position: 0, separate: false, mentionable: false, is_default: false }
}

async fn load_role(st: &AppState, id: Id) -> AppResult<RoleDef> {
    let r: Option<(i64, String, String, Vec<String>, i32, bool, bool)> =
        sqlx::query_as("SELECT id, name, color, perms, position, separate, mentionable FROM roles WHERE id = $1")
            .bind(id)
            .fetch_optional(&st.db)
            .await?;
    r.map(|(id, n, c, p, pos, sep, men)| RoleDef { position: pos, separate: sep, mentionable: men, ..role_def(id, n, c, p) })
        .ok_or(AppError::NotFound)
}

/// Ninguém concede nem mexe em permissão que não tem (sem escalar privilégio).
fn within(mine: &HashSet<Perm>, list: &[String]) -> AppResult<()> {
    if parse_perms(list)?.is_subset(mine) { Ok(()) } else { Err(AppError::Forbidden) }
}

async fn list_roles(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<RoleDef>>> {
    require_any_admin(&st, &u).await?;
    Ok(Json(all_role_defs(&st, true).await?))
}

/// Todos os cargos (base e extras) do mais alto ao mais baixo.
async fn all_role_defs(st: &AppState, with_perms: bool) -> AppResult<Vec<RoleDef>> {
    let rows: Vec<(i64, String, String, Vec<String>, i64, i32, bool, bool)> = sqlx::query_as(
        "SELECT r.id, r.name, r.color, r.perms, (SELECT count(*) FROM user_roles ur WHERE ur.role_id = r.id), \
                r.position, r.separate, r.mentionable FROM roles r",
    )
    .fetch_all(&st.db)
    .await?;
    let mut out = base_role_defs(st, true).await?;
    out.extend(rows.into_iter().map(|(id, n, c, p, m, pos, sep, men)| RoleDef {
        members: m,
        position: pos,
        separate: sep,
        mentionable: men,
        ..role_def(id, n, c, p)
    }));
    out.sort_by_key(|r| (r.position, r.id));
    let def = default_role_id(st).await?;
    for r in &mut out {
        r.is_default = r.id == def;
    }
    if !with_perms {
        for r in &mut out {
            r.perms.clear();
        }
    }
    Ok(out)
}

/// Lista pública de cargos (nome, cor, ordem, separar, mencionar), sem permissões: o app usa para
/// agrupar a lista de membros, pintar nomes e sugerir @cargo.
async fn public_roles(State(st): State<AppState>, Auth(_u): Auth) -> AppResult<Json<Vec<RoleDef>>> {
    Ok(Json(all_role_defs(&st, false).await?))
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
    let rows: Vec<(String, String, String, bool, i32, bool, bool)> =
        sqlx::query_as("SELECT role, name, color, hidden, position, separate, mentionable FROM base_roles").fetch_all(&st.db).await?;
    let mut out = Vec::new();
    for (idx, key) in ["owner", "admin", "member"].into_iter().enumerate() {
        let Some((_, name, color, hidden, position, separate, mentionable)) = rows.iter().find(|r| r.0 == key).cloned() else { continue };
        if hidden {
            continue;
        }
        let mut perms: Vec<String> =
            base_perm_set(st, Role::parse(key)).await?.into_iter().map(|p| p.as_str().to_string()).collect();
        perms.sort();
        let members = if with_counts {
            // quem tem o cargo marcado (Dono, Admin e Membro são marcações como as dos outros cargos)
            let (n,): (i64,) = sqlx::query_as(
                "SELECT count(*) FROM users u \
                 WHERE EXISTS (SELECT 1 FROM user_roles x WHERE x.user_id = u.id AND x.role_id = CASE $1 WHEN 'owner' THEN 1 WHEN 'admin' THEN 2 ELSE 3 END)",
            )
            .bind(key)
            .fetch_one(&st.db)
            .await?;
            n
        } else {
            0
        };
        out.push(RoleDef { id: idx as i64 + 1, name, color, perms, members, base: key.to_string(), position, separate, mentionable, is_default: false });
    }
    Ok(out)
}

/// Ícone do Dono supremo ao lado do nome ("" = oculto). Qualquer pessoa logada vê.
async fn get_crown(State(st): State<AppState>, Auth(_u): Auth) -> AppResult<Json<CrownDto>> {
    let r: Option<(Id, String, String)> =
        sqlx::query_as("SELECT id, crown_icon, crown_pos FROM users WHERE supreme").fetch_optional(&st.db).await?;
    let (user_id, icon, pos) = r.unwrap_or_default();
    Ok(Json(CrownDto { user_id, icon, pos }))
}

/// Só o Dono supremo troca ou oculta o ícone.
async fn set_crown(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<CrownDto>) -> AppResult<Json<CrownDto>> {
    if !is_supreme(&st, &u).await? {
        return Err(AppError::Forbidden);
    }
    let icon = req.icon.trim().to_string();
    if !icon.is_empty() && !CROWN_ICONS.contains(&icon.as_str()) {
        return Err(AppError::BadRequest("ícone inválido"));
    }
    let pos = if req.pos.is_empty() { "after".to_string() } else { req.pos.trim().to_string() };
    if !CROWN_POSITIONS.contains(&pos.as_str()) {
        return Err(AppError::BadRequest("posição inválida"));
    }
    sqlx::query("UPDATE users SET crown_icon = $2, crown_pos = $3 WHERE id = $1").bind(u.id).bind(&icon).bind(&pos).execute(&st.db).await?;
    roles_changed(&st).await;
    Ok(Json(CrownDto { user_id: u.id, icon, pos }))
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
    // cargo novo entra no fim da lista (abaixo de todos); depois se arrasta para onde quiser
    let (position,): (i32,) = sqlx::query_as(
        "SELECT COALESCE(max(p), -1) + 1 FROM (SELECT position AS p FROM roles UNION ALL SELECT position FROM base_roles) x",
    )
    .fetch_one(&st.db)
    .await?;
    let (separate, mentionable) = (req.separate.unwrap_or(false), req.mentionable.unwrap_or(false));
    let res = sqlx::query(
        "INSERT INTO roles (id, name, color, perms, created_at, position, separate, mentionable) VALUES ($1,$2,$3,$4,$5,$6,$7,$8)",
    )
        .bind(id)
        .bind(req.name.trim())
        .bind(&color)
        .bind(&perms)
        .bind(now_ms())
        .bind(position)
        .bind(separate)
        .bind(mentionable)
        .execute(&st.db)
        .await;
    if let Err(sqlx::Error::Database(e)) = &res {
        if e.is_unique_violation() {
            return Err(AppError::Conflict("já existe um cargo com esse nome"));
        }
    }
    res?;
    let snap = audit::RoleSnap::new(req.name.trim(), &color, &perms);
    let detail = format!("{} permissão(ões)\n\n{}", perms.len(), audit::role_snapshot(&snap));
    audit::record(&st, Some(&u), "role_create", req.name.trim(), &detail).await;
    roles_changed(&st).await;

    Ok(Json(RoleDef { position, separate, mentionable, ..role_def(id, req.name.trim().to_string(), color, perms) }))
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
    if !can_edit_role_pos(&st, &u, id).await? {
        return Err(AppError::Forbidden); // só cargos abaixo do seu mais alto
    }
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
    let (separate, mentionable) = (req.separate.unwrap_or(old.separate), req.mentionable.unwrap_or(old.mentionable));
    let res = sqlx::query("UPDATE roles SET name = $2, color = $3, perms = $4, separate = $5, mentionable = $6 WHERE id = $1")
        .bind(id)
        .bind(req.name.trim())
        .bind(&color)
        .bind(&perms)
        .bind(separate)
        .bind(mentionable)
        .execute(&st.db)
        .await;
    if let Err(sqlx::Error::Database(e)) = &res {
        if e.is_unique_violation() {
            return Err(AppError::Conflict("já existe um cargo com esse nome"));
        }
    }
    res?;
    let detail = audit::role_diff(
        &audit::RoleSnap::new(&old.name, &old.color, &old.perms),
        &audit::RoleSnap::new(req.name.trim(), &color, &perms),
    );
    if detail != audit::NOTHING_CHANGED {
        audit::record(&st, Some(&u), "role_update", req.name.trim(), &detail).await;
    }
    roles_changed(&st).await;

    Ok(Json(RoleDef { position: old.position, separate, mentionable, ..role_def(id, req.name.trim().to_string(), color, perms) }))
}

/// Edita nome, cor e permissões de um cargo base. As do Dono só o Dono supremo muda (e ele nunca perde as dele).
async fn update_base_role(
    st: &AppState,
    u: &User,
    mine: &HashSet<Perm>,
    key: &'static str,
    req: RoleReq,
) -> AppResult<Json<RoleDef>> {
    let base_id = match key { "owner" => 1, "admin" => 2, _ => 3 };
    if !can_edit_role_pos(st, u, base_id).await? {
        return Err(AppError::Forbidden); // só cargos abaixo do seu mais alto
    }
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
        // só o Dono supremo chega aqui; lista vazia = não mexe nas permissões do Dono
        if req.perms.is_empty() {
            let cur: Option<(Option<Vec<String>>,)> =
                sqlx::query_as("SELECT perms FROM base_roles WHERE role = 'owner'").fetch_optional(&st.db).await?;
            cur.and_then(|c| c.0)
        } else {
            let mut p: Vec<String> = parse_perms(&req.perms)?.into_iter().map(|p| p.as_str().to_string()).collect();
            p.sort();
            Some(p)
        }
    } else {
        within(mine, &req.perms)?;
        let mut p: Vec<String> = parse_perms(&req.perms)?.into_iter().map(|p| p.as_str().to_string()).collect();
        p.sort();
        Some(p)
    };
    let old = base_role_defs(st, false).await?.into_iter().find(|r| r.base == key).ok_or(AppError::NotFound)?;
    sqlx::query(
        "UPDATE base_roles SET name = $2, color = $3, perms = $4, separate = COALESCE($5, separate), mentionable = COALESCE($6, mentionable) WHERE role = $1",
    )
        .bind(key)
        .bind(req.name.trim())
        .bind(&color)
        .bind(&perms)
        .bind(req.separate)
        .bind(req.mentionable)
        .execute(&st.db)
        .await?;
    roles_changed(st).await;
    let all = base_role_defs(st, true).await?;
    if let Some(now) = all.iter().find(|r| r.base == key) {
        let detail = audit::role_diff(
            &audit::RoleSnap::new(&old.name, &old.color, &old.perms),
            &audit::RoleSnap::new(&now.name, &now.color, &now.perms),
        );
        if detail != audit::NOTHING_CHANGED {
            audit::record(st, Some(u), "role_update", &now.name, &detail).await;
        }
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
    if !can_edit_role_pos(&st, &u, id).await? {
        return Err(AppError::Forbidden); // só cargos abaixo do seu mais alto
    }
    if id == default_role_id(&st).await? && !is_supreme(&st, &u).await? {
        return Err(AppError::BadRequest("este é o cargo padrão: escolha outro cargo padrão antes de excluir"));
    }
    if let Some(key) = base_key(id) {
        // Dono, Admin e Membro também podem ser excluídos: o cargo some das listas e de quem o tinha.
        let old = base_role_defs(&st, true).await?.into_iter().find(|r| r.base == key);
        if old.is_none() {
            return Err(AppError::NotFound);
        }
        sqlx::query("UPDATE users SET role = 'member' WHERE role = $1 AND NOT supreme").bind(key).execute(&st.db).await?;
        sqlx::query("DELETE FROM user_roles WHERE role_id = $1").bind(id).execute(&st.db).await?;
        sqlx::query("UPDATE base_roles SET hidden = TRUE WHERE role = $1").bind(key).execute(&st.db).await?;
        if default_role_id(&st).await? == id {
            sqlx::query("UPDATE guilds SET default_role_id = 0").execute(&st.db).await?;
        }
        ensure_default_for_all(&st).await?;
        if let Some(r) = old {
            let name = r.name.clone();
            let detail = deleted_role_detail(r.members, audit::RoleSnap::new(&r.name, &r.color, &r.perms));
            audit::record(&st, Some(&u), "role_delete", &name, &detail).await;
        }
        roles_changed(&st).await;
        return Ok(Json(Health { status: "ok".into(), version: String::new() }));
    }
    let old = load_role(&st, id).await?;
    within(&mine, &old.perms)?;
    let (members,): (i64,) = sqlx::query_as("SELECT count(*) FROM user_roles WHERE role_id = $1").bind(id).fetch_one(&st.db).await?;
    sqlx::query("DELETE FROM roles WHERE id = $1").bind(id).execute(&st.db).await?;
    sqlx::query("DELETE FROM user_roles WHERE role_id = $1").bind(id).execute(&st.db).await?;
    if default_role_id(&st).await? == id {
        sqlx::query("UPDATE guilds SET default_role_id = 0").execute(&st.db).await?;
    }
    ensure_default_for_all(&st).await?;
    let name = old.name.clone();
    let detail = deleted_role_detail(members, audit::RoleSnap::new(&old.name, &old.color, &old.perms));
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
    if target.id == u.id && !is_supreme(&st, &u).await? {
        return Err(AppError::Forbidden); // ninguém se dá cargo
    }
    if target.id != u.id && !can_act_on(&st, &u, &target).await? {
        return Err(AppError::Forbidden);
    }
    if let Some(key) = base_key(role_id) {
        return change_base_role(st, u, target, key, role_id, add, mine).await;
    }
    let role = load_role(&st, role_id).await?;
    if !can_edit_role_pos(&st, &u, role_id).await? {
        return Err(AppError::Forbidden); // só dá e tira cargos abaixo do seu mais alto
    }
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
    ensure_default_for_all(&st).await?;
    let after = custom_role_names(&st, target.id).await?;
    let detail = format!("{}\n\nANTES\nCargos extras: {before}\n\nDEPOIS\nCargos extras: {after}", role.name);
    if before != after {
        audit::record(&st, Some(&u), if add { "role_assign" } else { "role_unassign" }, &target.username, &detail).await;
    }

    roles_changed(&st).await;
    let mut out = admin_user_by_id(&st, target.id).await?;
    if !sees_emails(&mine) && target.id != u.id {
        out.email = None;
    }
    Ok(Json(out))
}

/// Liga ou desliga Dono/Admin numa pessoa, como qualquer outro cargo. Membro é sempre ligado.
async fn change_base_role(
    st: AppState,
    u: User,
    target: User,
    key: &'static str,
    role_id: Id,
    add: bool,
    mine: HashSet<Perm>,
) -> AppResult<Json<AdminUser>> {
    let target_is_supreme = target.id == supreme_id(&st).await?;
    {
        let hidden: Option<(bool,)> = sqlx::query_as("SELECT hidden FROM base_roles WHERE role = $1").bind(key).fetch_optional(&st.db).await?;
        if add && hidden.map(|h| h.0).unwrap_or(false) {
            return Err(AppError::BadRequest("este cargo foi excluído"));
        }
    }
    // O Dono supremo pode tirar o próprio cargo Dono: as permissões e a proteção dele vêm de ser a
    // conta dele, não do cargo (veja `is_supreme`). Ninguém mais mexe na conta dele (can_act_on).
    // Dono: só quem é Dono dá e tira (como já era). Admin e Membro: só abaixo do seu cargo mais alto.
    if !can_edit_role_pos(&st, &u, role_id).await? {
        return Err(AppError::Forbidden);
    } else {
        let perms: Vec<String> = base_perm_set(&st, Role::parse(key)).await?.into_iter().map(|p| p.as_str().to_string()).collect();
        within(&mine, &perms)?;
    }
    // do Dono supremo só contam os cargos marcados (o campo `role` dele fica sempre em Dono)
    let main_of = |r: Role| if target_is_supreme { Role::Member } else { r };
    let before = base_roles_of(&st, target.id, main_of(target.role)).await?;
    if add {
        sqlx::query("INSERT INTO user_roles (user_id, role_id) VALUES ($1,$2) ON CONFLICT DO NOTHING")
            .bind(target.id).bind(role_id).execute(&st.db).await?;
    } else {
        sqlx::query("DELETE FROM user_roles WHERE user_id = $1 AND role_id = $2").bind(target.id).bind(role_id).execute(&st.db).await?;
    }
    ensure_default_for_all(&st).await?;
    // o campo `role` guarda o mais alto dos cargos base que a pessoa ficou com
    let mut now = vec![Role::Member];
    for (id,) in sqlx::query_as::<_, (i64,)>("SELECT role_id FROM user_roles WHERE user_id = $1 AND role_id IN (1, 2)")
        .bind(target.id).fetch_all(&st.db).await?
    {
        now.push(if id == 1 { Role::Owner } else { Role::Admin });
    }
    let mut top = if now.contains(&Role::Owner) { Role::Owner } else if now.contains(&Role::Admin) { Role::Admin } else { Role::Member };
    if target_is_supreme {
        top = Role::Owner; // o Dono supremo continua Dono para o sistema, com ou sem o cargo
    }
    sqlx::query("UPDATE users SET role = $2 WHERE id = $1").bind(target.id).bind(top.as_str()).execute(&st.db).await?;
    let after = base_roles_of(&st, target.id, main_of(top)).await?;
    if before != after {
        let name = base_role_name(&st, match key { "owner" => Role::Owner, "admin" => Role::Admin, _ => Role::Member }).await;
        let list = |v: &[Role]| v.iter().map(|r| r.as_str()).collect::<Vec<_>>().join(", ");
        let detail = format!("{name}\n\nANTES\nCargos base: {}\n\nDEPOIS\nCargos base: {}", list(&before), list(&after));
        audit::record(&st, Some(&u), if add { "role_assign" } else { "role_unassign" }, &target.username, &detail).await;
    }
    roles_changed(&st).await;
    let mut out = admin_user_by_id(&st, target.id).await?;
    if !sees_emails(&mine) && target.id != u.id {
        out.email = None;
    }
    Ok(Json(out))
}

/// Escolhe o cargo padrão do servidor. Quem não tem nenhum cargo passa a ter este na hora.
async fn set_default_role(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<DefaultRoleReq>,
) -> AppResult<Json<Vec<RoleDef>>> {
    let mine = perms_of(&st, &u).await?;
    if !mine.contains(&Perm::ManageRoles) {
        return Err(AppError::Forbidden);
    }
    let all = all_role_defs(&st, false).await?;
    if !all.iter().any(|r| r.id == req.role_id) {
        return Err(AppError::NotFound);
    }
    if !can_edit_role_pos(&st, &u, req.role_id).await? {
        return Err(AppError::Forbidden);
    }
    let before = all.iter().find(|r| r.is_default).map(|r| r.name.clone()).unwrap_or_else(|| "nenhum".into());
    sqlx::query("UPDATE guilds SET default_role_id = $1").bind(req.role_id).execute(&st.db).await?;
    ensure_default_for_all(&st).await?;
    let now = all.iter().find(|r| r.id == req.role_id).map(|r| r.name.clone()).unwrap_or_default();
    if before != now {
        let detail = format!("Cargo padrão\n\nANTES\n{before}\n\nDEPOIS\n{now}");
        audit::record(&st, Some(&u), "role_default", &now, &detail).await;
    }
    roles_changed(&st).await;
    Ok(Json(all_role_defs(&st, true).await?))
}

/// Reordena os cargos (arrastar na aba Cargos). Dono fica no topo e Membro no fim; quem não é Dono só
/// mexe nos cargos abaixo do seu mais alto, e o que está do seu cargo para cima não pode mudar.
async fn reorder_roles(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<RoleOrderReq>,
) -> AppResult<Json<Vec<RoleDef>>> {
    let mine = perms_of(&st, &u).await?;
    if !mine.contains(&Perm::ManageRoles) {
        return Err(AppError::Forbidden);
    }
    let old: Vec<RoleDef> = all_role_defs(&st, false).await?;
    let old_ids: Vec<Id> = old.iter().map(|r| r.id).collect();
    // a lista nova tem de ter exatamente os mesmos cargos, sem repetir
    let mut a = old_ids.clone();
    let mut b = req.order.clone();
    a.sort();
    b.sort();
    if a != b {
        return Err(AppError::BadRequest("a lista de cargos não confere"));
    }
    // do cargo mais alto de quem pede para cima, nada muda
    let rank = rank_of(&st, u.id).await?;
    let locked = if is_supreme(&st, &u).await? { 0 } else { old.iter().filter(|r| r.position <= rank).count() };
    if req.order[..locked] != old_ids[..locked] {
        return Err(AppError::Forbidden);
    }
    let mut tx = st.db.begin().await?;
    for (i, id) in req.order.iter().enumerate() {
        let pos: i32 = i as i32;
        match base_key(*id) {
            Some(key) => sqlx::query("UPDATE base_roles SET position = $2 WHERE role = $1").bind(key).bind(pos).execute(&mut *tx).await?,
            None => sqlx::query("UPDATE roles SET position = $2 WHERE id = $1").bind(id).bind(pos).execute(&mut *tx).await?,
        };
    }
    tx.commit().await?;
    let names: Vec<String> = req
        .order
        .iter()
        .filter_map(|id| old.iter().find(|r| r.id == *id).map(|r| r.name.clone()))
        .collect();
    let before: Vec<&str> = old.iter().map(|r| r.name.as_str()).collect();
    if names.iter().map(String::as_str).collect::<Vec<_>>() != before {
        let detail = format!(
            "Ordem dos cargos\n\nANTES\n{}\n\nDEPOIS\n{}",
            before.join(" > "),
            names.join(" > ")
        );
        audit::record(&st, Some(&u), "role_reorder", "Cargos", &detail).await;
    }
    roles_changed(&st).await;
    Ok(Json(all_role_defs(&st, true).await?))
}

/// Quem não tem (ou perdeu) a permissão VIP fica sem moldura e com a foto redonda.
pub(crate) async fn strip_vip_frames(st: &AppState) {
    let rows: Vec<(String,)> = sqlx::query_as("SELECT u.username FROM user_looks l JOIN users u ON u.id = l.user_id WHERE l.frame > 0 OR l.square")
        .fetch_all(&st.db)
        .await
        .unwrap_or_default();
    for (name,) in rows {
        let Ok(user) = find_user(st, &name).await else { continue };
        let Ok(perms) = perms_of(st, &user).await else { continue };
        if !perms.contains(&Perm::VipFrame) {
            let _ = sqlx::query("UPDATE user_looks SET frame = 0, square = FALSE WHERE user_id = $1").bind(user.id).execute(&st.db).await;
        }
    }
}

/// Avisa quem está conectado que cargos/permissões mudaram (atualiza painel e listas na hora).
/// Avisa todos de que alguém trocou o nome (ou o @), para atualizar em tudo sem reabrir.
pub(crate) async fn user_renamed(st: &AppState, user: &User) {
    let gid: Option<(Id,)> = sqlx::query_as("SELECT id FROM guilds ORDER BY id LIMIT 1").fetch_optional(&st.db).await.ok().flatten();
    if let Some((gid,)) = gid {
        st.publish(gid, None, &Event::UserRenamed { user: User { avatar: None, ..user.clone() } });
    }
}

pub(crate) async fn roles_changed(st: &AppState) {
    strip_vip_frames(st).await;
    let gid: Option<(Id,)> = sqlx::query_as("SELECT id FROM guilds ORDER BY id LIMIT 1")
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten();
    if let Some((gid,)) = gid {
        st.publish(gid, None, &Event::RolesChanged { guild_id: gid });
    }
}

/// Avisa os apps de que a lista de conversas diretas pode ter mudado (o aviso não diz nada além disso).
async fn dms_changed(st: &AppState) {
    let gid: Option<(Id,)> = sqlx::query_as("SELECT id FROM guilds ORDER BY id LIMIT 1").fetch_optional(&st.db).await.ok().flatten();
    if let Some((gid,)) = gid {
        st.publish(gid, None, &Event::DmChanged);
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
    dms_changed(&st).await;
    // quem está com o app aberto recarrega a lista de membros
    let guilds: Vec<(i64,)> = sqlx::query_as("SELECT guild_id FROM guild_members WHERE user_id = $1").bind(target.id).fetch_all(&st.db).await?;
    for (g,) in guilds {
        st.publish(g, None, &Event::RolesChanged { guild_id: g });
    }
    let label = |d: bool| if d { "desativada" } else { "ativa" };
    let detail = format!("Conta: {} → {}", label(was), label(req.disabled));
    if was != req.disabled {
        audit::record(&st, Some(&u), if req.disabled { "user_disable" } else { "user_enable" }, &target.username, &detail).await;

        let (title, text) = if req.disabled {
            ("Sua conta foi desativada", "Um administrador desativou a sua conta do Novinho. Fale com ele para saber o motivo.")
        } else {
            ("Sua conta foi reativada", "Um administrador reativou a sua conta. Você já pode entrar no Novinho.")
        };
        crate::notify::account(&st, target.id, Kind::Status, title, text).await;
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
    crate::dm::refuse(&st, cid).await?;
    if !valid_name(&req.name) {
        return Err(AppError::BadRequest("nome inválido"));
    }
    let old_name = channel_label(&st, cid).await;
    let cur: Option<(i64, Option<i64>)> = sqlx::query_as("SELECT guild_id, category_id FROM channels WHERE id = $1")
        .bind(cid)
        .fetch_optional(&st.db)
        .await?;
    let Some((cur_gid, cur_cat)) = cur else { return Err(AppError::NotFound) };
    if channel_name_taken(&st, cur_gid, cur_cat, &req.name, Some(cid)).await? {
        return Err(AppError::Conflict(DUP_CHANNEL));
    }
    let r: Option<(i64, i64, String, String, Option<i64>, i32)> = sqlx::query_as(
        "UPDATE channels SET name = $2 WHERE id = $1 RETURNING id, guild_id, name, kind, category_id, position",
    )
    .bind(cid)
    .bind(req.name.trim())
    .fetch_optional(&st.db)
    .await?;
    let Some((id, guild_id, name, kind, category_id, position)) = r else { return Err(AppError::NotFound) };
    let kind = ChannelKind::parse(&kind).ok_or(AppError::Internal("tipo de canal".into()))?;
    // `restricted` e `last_message_id` o app relê na lista de canais
    let ch = Channel { id, guild_id, name, kind, category_id, position, restricted: false, last_message_id: None };
    if old_name != ch.name {
        audit::record(&st, Some(&u), "channel_update", &ch.name, &format!("Nome: {old_name} → {}", ch.name)).await;
    }

    st.publish(guild_id, None, &Event::ChannelUpdate(ch.clone()));
    Ok(Json(ch))
}

async fn delete_channel(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
) -> AppResult<Json<Health>> {
    require(&st, &u, Perm::ManageChannels).await?;
    crate::dm::refuse(&st, cid).await?;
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
    if target.id != u.id && !can_act_on(&st, &u, &target).await? {
        return Err(AppError::Forbidden);
    }
    let Some(cur) = st.presence.voice_of(target.id) else {
        return Err(AppError::Conflict("a pessoa não está em uma call"));
    };
    let Some((gid, _)) = guild_of_channel(&st, cur).await? else { return Err(AppError::NotFound) };
    match req.channel_id {
        None => {
            st.presence.set_voice(target.id, None);
            st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: None, user: target.clone(), status: Default::default() });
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
                let status = st.presence.status_of(target.id);
                st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: Some(cid), user: target.clone(), status });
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
    if target.id != u.id && !can_act_on(&st, &u, &target).await? {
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
    crate::dm::refuse(&st, cid).await?;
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
    let (cur_cat, cur_name): (Option<i64>, String) =
        sqlx::query_as("SELECT category_id, name FROM channels WHERE id = $1").bind(cid).fetch_one(&st.db).await?;
    if cur_cat != req.category_id && channel_name_taken(&st, gid, req.category_id, &cur_name, Some(cid)).await? {
        return Err(AppError::Conflict("a categoria de destino já tem um canal com esse nome"));
    }
    let mut sibs: Vec<(i64,)> = sqlx::query_as(
        "SELECT id FROM channels c WHERE guild_id = $1 AND category_id IS NOT DISTINCT FROM $2 AND id <> $3 AND NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = c.id) ORDER BY position, id",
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
    if category_name_taken(&st, gid, name, Some(cid)).await? {
        return Err(AppError::Conflict(DUP_CATEGORY));
    }
    sqlx::query("UPDATE categories SET name = $2 WHERE id = $1").bind(cid).bind(name).execute(&st.db).await?;
    if old_name != name {
        audit::record(&st, Some(&u), "category_update", name, &format!("Nome: {old_name} → {name}")).await;
    }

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

/// Parece um arquivo SVG (texto começando com <?xml, <svg ou comentário/doctype que leva a um <svg).
fn is_svg(b: &[u8]) -> bool {
    let head = &b[..b.len().min(4096)];
    let Ok(t) = std::str::from_utf8(head).or_else(|e| std::str::from_utf8(&head[..e.valid_up_to()])) else { return false };
    let t = t.trim_start_matches('\u{feff}').trim_start();
    (t.starts_with("<?xml") || t.starts_with("<svg") || t.starts_with("<!--") || t.starts_with("<!DOCTYPE")) && t.contains("<svg")
}

/// Desenha o SVG num PNG quadrado de até `max` px no lado maior. Não lê arquivos nem endereços
/// externos (imagens embutidas por link são ignoradas); scripts e eventos não existem no PNG.
pub(crate) fn svg_to_png(src: &[u8], max: u32) -> Option<Vec<u8>> {
    use resvg::{tiny_skia, usvg};
    static FONTS: std::sync::LazyLock<usvg::FontdbResolver> = std::sync::LazyLock::new(usvg::FontdbResolver::system);
    let mut res = usvg::Resolvers { font: &*FONTS, ..Default::default() };
    res.image_href.resolve_string = Box::new(|_, _, _| None);
    let tree = usvg::Tree::from_data(src, &usvg::Options::default(), &res).ok()?;
    let sz = tree.size();
    let (w, h) = (sz.width().max(1.0), sz.height().max(1.0));
    let k = max as f32 / w.max(h);
    let (pw, ph) = (((w * k).round() as u32).max(1), ((h * k).round() as u32).max(1));
    let mut pm = tiny_skia::Pixmap::new(pw, ph)?;
    resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
    pm.encode_png().ok()
}

/// Só letras e números minúsculos, sem acento (igual ao `translate` + `regexp_replace` da busca dos logs).
fn search_key(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}
