//! Acesso restrito a canais/categorias, apagar mensagens, foto e banner de perfil.

use std::collections::{HashMap, HashSet};

use axum::{
    body::Bytes,
    extract::{Path, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use novinho_proto::*;

use crate::api::{channel_guild, perms_of, require};
use crate::app::{AppError, AppResult, AppState};
use crate::audit;
use crate::auth::Auth;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/channels/{id}/messages/{mid}", axum::routing::delete(delete_message).patch(edit_message))
        .route("/channels/{id}/access", get(channel_access_get).put(channel_access_put))
        .route("/categories/{id}/access", get(category_access_get).put(category_access_put))
        .route("/channels/{id}/viewers", get(channel_viewers_get))
        .route("/me/avatar", put(put_avatar).delete(del_avatar).layer(axum::extract::DefaultBodyLimit::max(novinho_proto::ATTACH_MAX_UNLIMITED + 4096)))
        .route("/me/banner", put(put_banner).delete(del_banner).layer(axum::extract::DefaultBodyLimit::max(novinho_proto::ATTACH_MAX_UNLIMITED + 4096)))
        // painel de administração: trocar ou tirar a foto e o banner de outra conta
        .route("/admin/users/{username}/avatar", put(admin_put_avatar).delete(admin_del_avatar).layer(axum::extract::DefaultBodyLimit::max(novinho_proto::ATTACH_MAX_UNLIMITED + 4096)))
        .route("/admin/users/{username}/banner", put(admin_put_banner).delete(admin_del_banner).layer(axum::extract::DefaultBodyLimit::max(novinho_proto::ATTACH_MAX_UNLIMITED + 4096)))
        .route("/me/bio", put(put_bio))
        .route("/users/{id}/bio", get(get_bio))
        .route("/me/colors", put(put_colors))
        .route("/profile-colors", get(profile_colors))
        .route("/users/{id}/avatar", get(get_avatar))
        .route("/users/{id}/banner", get(get_banner))
}

// ---------- acesso a canais ----------

/// Regras de acesso carregadas para UMA pessoa.
pub struct Access {
    rules: HashMap<(String, Id), Vec<(String, Id)>>,
    uid: Id,
    my_roles: HashSet<Id>,
    staff: bool,
}

impl Access {
    pub async fn load(st: &AppState, u: &User) -> AppResult<Access> {
        let rows: Vec<(String, i64, String, i64)> =
            sqlx::query_as("SELECT target_kind, target_id, subject_kind, subject_id FROM channel_access")
                .fetch_all(&st.db)
                .await?;
        let mut rules: HashMap<(String, Id), Vec<(String, Id)>> = HashMap::new();
        for (tk, tid, sk, sid) in rows {
            rules.entry((tk, tid)).or_default().push((sk, sid));
        }
        let roles: Vec<(i64,)> = sqlx::query_as("SELECT role_id FROM user_roles WHERE user_id = $1")
            .bind(u.id)
            .fetch_all(&st.db)
            .await?;
        let staff = u.role == Role::Owner || perms_of(st, u).await?.contains(&Perm::ManageChannels);
        Ok(Access { rules, uid: u.id, my_roles: roles.into_iter().map(|(r,)| r).collect(), staff })
    }

    fn passes(&self, kind: &str, id: Id) -> bool {
        match self.rules.get(&(kind.to_string(), id)) {
            None => true,
            Some(list) => list.iter().any(|(k, s)| {
                (k == "user" && *s == self.uid) || (k == "role" && self.my_roles.contains(s))
            }),
        }
    }

    pub fn can_view(&self, channel: Id, category: Option<Id>) -> bool {
        self.staff || (category.is_none_or(|c| self.passes("category", c)) && self.passes("channel", channel))
    }

    /// O canal (ou a categoria dele) tem lista de quem pode entrar?
    pub fn restricted(&self, channel: Id, category: Option<Id>) -> bool {
        self.rules.contains_key(&("channel".to_string(), channel))
            || category.is_some_and(|c| self.rules.contains_key(&("category".to_string(), c)))
    }

    pub fn can_view_category(&self, category: Id) -> bool {
        self.staff || self.passes("category", category)
    }
}

/// Falha (404, para não revelar que existe) se a pessoa não pode ver o canal.
pub async fn require_view(st: &AppState, u: &User, channel: Id) -> AppResult<()> {
    // conversa direta: só os dois, seja qual for o cargo de quem pede
    if let Some(pair) = crate::dm::pair_of(st, channel).await? {
        return crate::dm::require_participant(st, u.id, pair).await;
    }
    let r: Option<(Option<i64>,)> = sqlx::query_as("SELECT category_id FROM channels WHERE id = $1")
        .bind(channel)
        .fetch_optional(&st.db)
        .await?;
    let Some((category,)) = r else { return Err(AppError::NotFound) };
    if Access::load(st, u).await?.can_view(channel, category) {
        Ok(())
    } else {
        Err(AppError::NotFound)
    }
}

/// Quem pode ver o canal, ou `None` se ele é aberto a todos.
pub async fn channel_viewers(st: &AppState, channel: Id) -> AppResult<Option<HashSet<Id>>> {
    if let Some((a, b)) = crate::dm::pair_of(st, channel).await? {
        return Ok(Some(crate::dm::only(a, b)));
    }
    let r: Option<(Option<i64>, i64)> = sqlx::query_as("SELECT category_id, guild_id FROM channels WHERE id = $1")
        .bind(channel)
        .fetch_optional(&st.db)
        .await?;
    let Some((category, gid)) = r else { return Ok(None) };
    let (n,): (i64,) = sqlx::query_as(
        "SELECT count(*) FROM channel_access WHERE (target_kind = 'channel' AND target_id = $1) \
         OR (target_kind = 'category' AND target_id = $2)",
    )
    .bind(channel)
    .bind(category)
    .fetch_one(&st.db)
    .await?;
    if n == 0 {
        return Ok(None);
    }
    let members: Vec<(i64, String)> = sqlx::query_as(
        "SELECT u.id, u.role FROM users u JOIN guild_members m ON m.user_id = u.id WHERE m.guild_id = $1",
    )
    .bind(gid)
    .fetch_all(&st.db)
    .await?;
    let mut out = HashSet::new();
    for (id, role) in members {
        let user = User { id, username: String::new(), display_name: String::new(), role: Role::parse(&role), avatar: None };
        if Access::load(st, &user).await?.can_view(channel, category) {
            out.insert(id);
        }
    }
    Ok(Some(out))
}

/// Publica um evento de canal: só para quem pode ver, se o canal for privado.
pub async fn publish_channel(st: &AppState, gid: Id, channel: Id, ev: &Event) {
    match channel_viewers(st, channel).await {
        Ok(Some(set)) => st.publish_to(gid, set, ev),
        Ok(None) => st.publish(gid, None, ev),
        // sem saber quem pode ver, não manda para ninguém
        Err(_) => {}
    }
}

async fn access_get(st: &AppState, u: &User, kind: &str, id: Id) -> AppResult<Json<AccessList>> {
    require(st, u, Perm::ManageChannels).await?;
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT subject_kind, subject_id FROM channel_access WHERE target_kind = $1 AND target_id = $2 ORDER BY subject_kind, subject_id",
    )
    .bind(kind)
    .bind(id)
    .fetch_all(&st.db)
    .await?;
    Ok(Json(AccessList { subjects: rows.into_iter().map(|(kind, id)| AccessRef { kind, id }).collect() }))
}

async fn access_put(st: &AppState, u: &User, kind: &str, id: Id, req: AccessList) -> AppResult<StatusCode> {
    require(st, u, Perm::ManageChannels).await?;
    if kind == "channel" {
        crate::dm::refuse(st, id).await?;
    }
    if req.subjects.len() > 300 {
        return Err(AppError::BadRequest("muitas entradas"));
    }
    let target: Option<(i64, String)> = if kind == "channel" {
        sqlx::query_as("SELECT guild_id, name FROM channels WHERE id = $1").bind(id).fetch_optional(&st.db).await?
    } else {
        sqlx::query_as("SELECT guild_id, name FROM categories WHERE id = $1").bind(id).fetch_optional(&st.db).await?
    };
    let (gid, name) = target.ok_or(AppError::NotFound)?;
    for s in &req.subjects {
        let ok = match s.kind.as_str() {
            "role" => {
                (1..=3).contains(&s.id)
                    || sqlx::query_as::<_, (i64,)>("SELECT id FROM roles WHERE id = $1").bind(s.id).fetch_optional(&st.db).await?.is_some()
            }
            "user" => sqlx::query_as::<_, (i64,)>("SELECT id FROM users WHERE id = $1").bind(s.id).fetch_optional(&st.db).await?.is_some(),
            _ => false,
        };
        if !ok {
            return Err(AppError::BadRequest("cargo ou pessoa inválida"));
        }
    }
    let before = access_names(st, kind, id).await?;
    let mut tx = st.db.begin().await?;
    sqlx::query("DELETE FROM channel_access WHERE target_kind = $1 AND target_id = $2")

        .bind(kind)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    for s in &req.subjects {
        sqlx::query(
            "INSERT INTO channel_access (target_kind, target_id, subject_kind, subject_id) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING",
        )
        .bind(kind)
        .bind(id)
        .bind(&s.kind)
        .bind(s.id)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    let after = access_names(st, kind, id).await?;
    let detail = format!("Agora: {after}\n\nANTES\n{before}\n\nDEPOIS\n{after}");
    if before != after {
        audit::record(st, Some(u), "access_update", &name, &detail).await;
    }

    kick_unauthorized(st, gid, kind, id).await;
    st.publish(gid, None, &Event::LayoutChanged { guild_id: gid });
    Ok(StatusCode::NO_CONTENT)
}

/// Quem tem acesso, pelos nomes ("todo mundo" se aberto).
async fn access_names(st: &AppState, kind: &str, id: Id) -> AppResult<String> {
    let rows: Vec<(String,)> = sqlx::query_as(
        "SELECT CASE WHEN a.subject_kind = 'user' \
                THEN '@' || COALESCE((SELECT username FROM users WHERE id = a.subject_id), 'removido') \
                ELSE COALESCE((SELECT name FROM roles WHERE id = a.subject_id), \
                     (SELECT name FROM base_roles WHERE role = CASE a.subject_id WHEN 1 THEN 'owner' WHEN 2 THEN 'admin' WHEN 3 THEN 'member' END), \
                     'cargo removido') END \
         FROM channel_access a WHERE a.target_kind = $1 AND a.target_id = $2 ORDER BY 1",
    )
    .bind(kind)
    .bind(id)
    .fetch_all(&st.db)
    .await?;
    if rows.is_empty() {
        return Ok("todo mundo".into());
    }
    Ok(rows.into_iter().map(|r| r.0).collect::<Vec<_>>().join(", "))
}

/// Quem está numa call que acabou de ficar privada e perdeu o acesso é desconectado.

async fn kick_unauthorized(st: &AppState, gid: Id, kind: &str, id: Id) {
    let chans: Vec<(i64, Option<i64>)> = if kind == "channel" {
        sqlx::query_as("SELECT id, category_id FROM channels WHERE id = $1 AND kind = 'voice'").bind(id).fetch_all(&st.db).await
    } else {
        sqlx::query_as("SELECT id, category_id FROM channels WHERE category_id = $1 AND kind = 'voice'").bind(id).fetch_all(&st.db).await
    }
    .unwrap_or_default();
    for (ch, category) in chans {
        for (_, uid) in st.presence.voice_in(&[ch]) {
            let row: Option<(String, String, String)> = sqlx::query_as("SELECT username, display_name, role FROM users WHERE id = $1")
                .bind(uid)
                .fetch_optional(&st.db)
                .await
                .ok()
                .flatten();
            let Some((username, display_name, role)) = row else { continue };
            let user = User { id: uid, username, display_name, role: Role::parse(&role), avatar: None };
            let Ok(a) = Access::load(st, &user).await else { continue };
            if !a.can_view(ch, category) {
                st.presence.set_voice(uid, None);
                st.send_to(uid, &Event::VoiceForce { channel_id: None });
                st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: None, user, status: Default::default() });
            }
        }
    }
}

/// Quem pode ver o canal: `null` se é aberto a todos (a lista de membros mostra só essas pessoas).
async fn channel_viewers_get(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<Json<Option<Vec<Id>>>> {
    require_view(&st, &u, id).await?;
    Ok(Json(channel_viewers(&st, id).await?.map(|s| s.into_iter().collect())))
}

async fn channel_access_get(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<Json<AccessList>> {
    access_get(&st, &u, "channel", id).await
}
async fn category_access_get(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<Json<AccessList>> {
    access_get(&st, &u, "category", id).await
}
async fn channel_access_put(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>, Json(req): Json<AccessList>) -> AppResult<StatusCode> {
    access_put(&st, &u, "channel", id, req).await
}
async fn category_access_put(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>, Json(req): Json<AccessList>) -> AppResult<StatusCode> {
    access_put(&st, &u, "category", id, req).await
}

// ---------- editar mensagem ----------

/// Só o autor edita a própria mensagem (nem o dono edita a dos outros).
async fn edit_message(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path((cid, mid)): Path<(Id, Id)>,
    Json(req): Json<novinho_proto::EditMessageReq>,
) -> AppResult<StatusCode> {
    let gid = channel_guild(&st, cid, u.id).await?;
    require_view(&st, &u, cid).await?;
    crate::dm::require_unblocked(&st, cid).await?;
    let content = req.content.trim();
    if content.chars().count() > 4000 {
        return Err(AppError::BadRequest("mensagem vazia ou maior que 4000 caracteres"));
    }
    let r: Option<(Option<i64>, i64, String, Option<bool>)> =
        sqlx::query_as("SELECT author_id, created_at, content, attach_image FROM messages WHERE id = $1 AND channel_id = $2")
            .bind(mid)
            .bind(cid)
            .fetch_optional(&st.db)
            .await?;
    let Some((author, created_at, old_text, attach_image)) = r else { return Err(AppError::NotFound) };
    if author != Some(u.id) {
        return Err(AppError::Forbidden);
    }
    // com anexo, o texto pode ficar vazio
    if content.is_empty() && attach_image.is_none() {
        return Err(AppError::BadRequest("mensagem vazia ou maior que 4000 caracteres"));
    }
    let list = match attach_image {
        Some(image) => crate::media::attachments_for(&st, &[(mid, image)]).await?.remove(&mid).unwrap_or_default(),
        None => Vec::new(),
    };
    sqlx::query("UPDATE messages SET content = $2, edited_at = $3 WHERE id = $1")
        .bind(mid)
        .bind(content)
        .bind(crate::app::now_ms())
        .execute(&st.db)
        .await?;
    // o texto de uma conversa direta nunca vai para os Logs
    if crate::dm::pair_of(&st, cid).await?.is_none() {
        let label = crate::api::channel_label(&st, cid).await;
    audit::record(&st, Some(&u), "message_edit", &label, &format!("Antes: {old_text}

Depois: {content}")).await;
    }
    let mut msg = novinho_proto::Message { id: mid, channel_id: cid, guild_id: gid, author: u, content: content.to_string(), created_at, edited: true, attachment: None, attachments: Vec::new(), reply_to: None, reactions: Vec::new(), pinned: false };
    msg.set_attachments(list);
    publish_channel(&st, gid, cid, &Event::MessageUpdate(msg)).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- apagar mensagem ----------

/// Qualquer pessoa apaga as próprias mensagens; quem tem "Gerenciar mensagens" apaga as de todos.
async fn delete_message(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path((cid, mid)): Path<(Id, Id)>,
) -> AppResult<StatusCode> {
    let gid = channel_guild(&st, cid, u.id).await?;
    require_view(&st, &u, cid).await?;
    let r: Option<(Option<i64>, Option<String>, String)> = sqlx::query_as(
        "SELECT m.author_id, u.username, m.content FROM messages m LEFT JOIN users u ON u.id = m.author_id WHERE m.id = $1 AND m.channel_id = $2",
    )
    .bind(mid)
    .bind(cid)
    .fetch_optional(&st.db)
    .await?;
    let Some((author, author_name, old_text)) = r else { return Err(AppError::NotFound) };
    let own = author == Some(u.id);
    let direct = crate::dm::pair_of(&st, cid).await?.is_some();
    if !own {
        // numa conversa direta cada um só apaga o que é seu
        if direct {
            return Err(AppError::Forbidden);
        }
        require(&st, &u, Perm::ManageMessages).await?;
    }
    let attached: Vec<(String,)> =
        sqlx::query_as("SELECT name FROM media WHERE message_id = $1 AND trashed_at IS NULL ORDER BY created_at, id").bind(mid).fetch_all(&st.db).await?;
    // o gatilho do banco manda o anexo para a Lixeira
    sqlx::query("DELETE FROM messages WHERE id = $1").bind(mid).execute(&st.db).await?;
    let label = crate::api::channel_label(&st, cid).await;
    let whose = if own { String::new() } else { format!(" (de @{})", author_name.unwrap_or_default()) };
    let anexo = match attached.as_slice() {
        [] => None,
        [(n,)] => Some(format!("anexo {n} (foi para a Lixeira)")),
        many => Some(format!("{} anexos ({}) (foram para a Lixeira)", many.len(), many.iter().map(|(n,)| n.as_str()).collect::<Vec<_>>().join(", "))),
    };
    // a 1ª linha é o resumo da tabela: sem texto, o que aparece é o anexo
    let what = match anexo {
        Some(a) if old_text.is_empty() => a,
        Some(a) => format!("{old_text}\nCom {a}"),
        None => old_text,
    };
    if !direct {
        audit::record(&st, Some(&u), "message_delete", &label, &format!("Apagou{whose}: {what}")).await;
    }

    publish_channel(&st, gid, cid, &Event::MessageDelete { guild_id: gid, channel_id: cid, message_id: mid }).await;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- foto e banner ----------

const AVATAR_MAX: usize = 2 * 1024 * 1024;
const BANNER_MAX: usize = 2 * 1024 * 1024;
/// GIF animado (exige a permissão "Banner animado"); o limite do corpo da requisição é um pouco acima de 2 MB.
const BANNER_GIF_MAX: usize = 2 * 1024 * 1024;

fn image_type(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

async fn save_image(st: &AppState, u: &User, avatar: bool, data: Option<Bytes>, max: usize) -> AppResult<StatusCode> {
    save_image_for(st, u, u.id, avatar, data, max).await
}

/// Grava a foto ou o banner da conta `target` (os limites seguem as permissões de quem envia).
async fn save_image_for(st: &AppState, u: &User, target: Id, avatar: bool, data: Option<Bytes>, max: usize) -> AppResult<StatusCode> {
    if let Some(b) = &data {
        // quem tem "Ignorar limites" não tem teto de 2 MB (vale o teto geral de anexos)
        let unlimited = perms_of(st, u).await?.contains(&Perm::IgnoreLimits);
        let (max, gif_max) = if unlimited { (novinho_proto::ATTACH_MAX_UNLIMITED, novinho_proto::ATTACH_MAX_UNLIMITED) } else { (max, BANNER_GIF_MAX) };
        let kind = image_type(b).ok_or(AppError::BadRequest("formato inválido (use PNG, JPEG ou GIF)"))?;
        if kind == "image/gif" {
            // GIF na foto ou no banner: só com a permissão "GIF animado"
            require(st, u, Perm::AnimatedBanner).await.map_err(|_| AppError::BadRequest("você não tem permissão para usar GIF"))?;
            if b.len() > gif_max {
                return Err(AppError::BadRequest("GIF grande demais"));
            }
        } else if b.len() > max {
            return Err(AppError::BadRequest("imagem grande demais"));
        }
    }
    let bytes: Option<Vec<u8>> = data.map(|b| b.to_vec());
    let q = if avatar { "UPDATE users SET avatar_img = $2 WHERE id = $1" } else { "UPDATE users SET banner_img = $2 WHERE id = $1" };
    sqlx::query(q).bind(target).bind(bytes).execute(&st.db).await?;
    let guilds: Vec<(i64,)> = sqlx::query_as("SELECT guild_id FROM guild_members WHERE user_id = $1").bind(target).fetch_all(&st.db).await?;
    for (g,) in guilds {
        st.publish(g, None, &Event::ProfileUpdate { user_id: target });
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Mesma regra de editar a conta no painel: "Editar usuários" e só em quem está abaixo (ou em si).
async fn admin_image(st: &AppState, u: &User, username: &str, avatar: bool, data: Option<Bytes>) -> AppResult<StatusCode> {
    require(st, u, Perm::EditUsers).await?;
    let target = crate::api::find_user(st, username).await?;
    if target.id != u.id && !crate::api::can_act_on(st, u, &target).await? {
        return Err(AppError::Forbidden);
    }
    let removed = data.is_none();
    let r = save_image_for(st, u, target.id, avatar, data, if avatar { AVATAR_MAX } else { BANNER_MAX }).await?;
    let what = match (avatar, removed) { (true, false) => "trocou a foto", (true, true) => "tirou a foto", (false, false) => "trocou o banner", (false, true) => "tirou o banner" };
    audit::record(st, Some(u), "user_update", &target.username, &format!("{what} de @{}", target.username)).await;
    Ok(r)
}
async fn admin_put_avatar(State(st): State<AppState>, Auth(u): Auth, Path(n): Path<String>, body: Bytes) -> AppResult<StatusCode> {
    admin_image(&st, &u, &n, true, Some(body)).await
}
async fn admin_del_avatar(State(st): State<AppState>, Auth(u): Auth, Path(n): Path<String>) -> AppResult<StatusCode> {
    admin_image(&st, &u, &n, true, None).await
}
async fn admin_put_banner(State(st): State<AppState>, Auth(u): Auth, Path(n): Path<String>, body: Bytes) -> AppResult<StatusCode> {
    admin_image(&st, &u, &n, false, Some(body)).await
}
async fn admin_del_banner(State(st): State<AppState>, Auth(u): Auth, Path(n): Path<String>) -> AppResult<StatusCode> {
    admin_image(&st, &u, &n, false, None).await
}

async fn put_avatar(State(st): State<AppState>, Auth(u): Auth, body: Bytes) -> AppResult<StatusCode> {
    save_image(&st, &u, true, Some(body), AVATAR_MAX).await
}
async fn del_avatar(State(st): State<AppState>, Auth(u): Auth) -> AppResult<StatusCode> {
    save_image(&st, &u, true, None, AVATAR_MAX).await
}
async fn put_banner(State(st): State<AppState>, Auth(u): Auth, body: Bytes) -> AppResult<StatusCode> {
    save_image(&st, &u, false, Some(body), BANNER_MAX).await
}
async fn del_banner(State(st): State<AppState>, Auth(u): Auth) -> AppResult<StatusCode> {
    save_image(&st, &u, false, None, BANNER_MAX).await
}

async fn get_image(st: &AppState, uid: Id, avatar: bool) -> AppResult<Response> {
    let q = if avatar { "SELECT avatar_img FROM users WHERE id = $1" } else { "SELECT banner_img FROM users WHERE id = $1" };
    let r: Option<(Option<Vec<u8>>,)> = sqlx::query_as(q).bind(uid).fetch_optional(&st.db).await?;
    match r {
        Some((Some(b),)) => {
            let ct = image_type(&b).unwrap_or("application/octet-stream");
            Ok(([(header::CONTENT_TYPE, ct), (header::CACHE_CONTROL, "no-cache")], b).into_response())
        }
        _ => Err(AppError::NotFound),
    }
}

async fn get_avatar(State(st): State<AppState>, Auth(_u): Auth, Path(id): Path<Id>) -> AppResult<Response> {
    get_image(&st, id, true).await
}
async fn get_banner(State(st): State<AppState>, Auth(_u): Auth, Path(id): Path<Id>) -> AppResult<Response> {
    get_image(&st, id, false).await
}

// ---------- descrição do perfil ----------

#[derive(serde::Deserialize, serde::Serialize)]
struct BioBody {
    bio: String,
}

pub const BIO_MAX: usize = 190;

async fn put_bio(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<BioBody>) -> AppResult<StatusCode> {
    let bio = req.bio.trim();
    if bio.chars().count() > BIO_MAX {
        return Err(AppError::BadRequest("a descrição pode ter no máximo 190 caracteres"));
    }
    sqlx::query("UPDATE users SET bio = $2 WHERE id = $1").bind(u.id).bind(bio).execute(&st.db).await?;
    let guilds: Vec<(i64,)> = sqlx::query_as("SELECT guild_id FROM guild_members WHERE user_id = $1").bind(u.id).fetch_all(&st.db).await?;
    for (g,) in guilds {
        st.publish(g, None, &Event::ProfileUpdate { user_id: u.id });
    }
    Ok(StatusCode::NO_CONTENT)
}

/// "#rrggbb" ou vazio (volta à cor automática).
fn valid_color(c: &str) -> bool {
    c.is_empty() || (c.len() == 7 && c.starts_with('#') && c[1..].chars().all(|x| x.is_ascii_hexdigit()))
}

async fn put_colors(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<ProfileColors>) -> AppResult<StatusCode> {
    if !valid_color(&req.avatar) || !valid_color(&req.banner) {
        return Err(AppError::BadRequest("cor inválida (use #rrggbb)"));
    }
    sqlx::query("UPDATE users SET avatar_color = $2, banner_color = $3 WHERE id = $1")
        .bind(u.id)
        .bind(&req.avatar)
        .bind(&req.banner)
        .execute(&st.db)
        .await?;
    let guilds: Vec<(i64,)> = sqlx::query_as("SELECT guild_id FROM guild_members WHERE user_id = $1").bind(u.id).fetch_all(&st.db).await?;
    for (g,) in guilds {
        st.publish(g, None, &Event::ProfileUpdate { user_id: u.id });
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Só quem escolheu alguma cor (o resto usa a automática).
async fn profile_colors(State(st): State<AppState>, Auth(_u): Auth) -> AppResult<Json<Vec<ProfileColors>>> {
    let rows: Vec<(i64, String, String)> =
        sqlx::query_as("SELECT id, avatar_color, banner_color FROM users WHERE avatar_color <> '' OR banner_color <> ''")
            .fetch_all(&st.db)
            .await?;
    Ok(Json(rows.into_iter().map(|(user_id, avatar, banner)| ProfileColors { user_id, avatar, banner }).collect()))
}

async fn get_bio(State(st): State<AppState>, Auth(_u): Auth, Path(id): Path<Id>) -> AppResult<Json<BioBody>> {
    let r: Option<(String,)> = sqlx::query_as("SELECT bio FROM users WHERE id = $1").bind(id).fetch_optional(&st.db).await?;
    let (bio,) = r.ok_or(AppError::NotFound)?;
    Ok(Json(BioBody { bio }))
}
