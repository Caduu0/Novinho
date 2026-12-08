//! Anexos do chat, Galeria e Lixeira do painel admin.
//! O que remove foto, banner, print ou mensagem não precisa passar por aqui: os gatilhos do banco
//! (migração 0021) guardam tudo na Lixeira.

use std::collections::HashMap;

use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, State},
    http::{header, StatusCode},
    response::{IntoResponse, Response},
    routing::{delete, get, post},
    Json, Router,
};
use novinho_proto::*;
use sqlx::Row;

use crate::api::{channel_guild, channel_label, password_hash_of, perms_of, require_tab};
use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::{self, Auth};
use crate::extras::{publish_channel, require_view};

/// Posições das abas no painel (ver `Perm::tab`).
const TAB_GALLERY: usize = 7;
const TAB_TRASH: usize = 8;
const PAGE: i64 = 24;
/// Nome e texto do anexo vão em JSON antes dos bytes.
const META_MAX: usize = 32 * 1024;

pub fn router() -> Router<AppState> {
    Router::new()
        .route(
            "/channels/{id}/attachments",
            post(send_attachment).layer(DefaultBodyLimit::max(ATTACH_MAX_UNLIMITED + META_MAX + 4)),
        )
        .route(
            "/channels/{id}/attachments/batch",
            post(send_attachments).layer(DefaultBodyLimit::max(ATTACH_BATCH_BYTES + META_MAX + 4)),
        )
        .route("/attachments/{id}", get(get_attachment))
        .route("/admin/media", get(list_media))
        .route("/admin/media/{source}/{id}", get(get_media))
        .route("/admin/media/{source}/{id}/trash", post(trash_media))
        .route("/admin/trash/empty", post(empty_trash))
        .route("/admin/trash/{id}/restore", post(restore_media))
        .route("/admin/trash/{id}", delete(purge_media))
}

/// Coloca em cada mensagem os anexos dela (histórico do canal e lista de fixadas).
pub async fn load_attachments(st: &AppState, msgs: &mut [Message]) -> AppResult<()> {
    let ids: Vec<i64> = msgs.iter().map(|m| m.id).collect();
    let with: Vec<(i64, bool)> =
        sqlx::query_as("SELECT id, attach_image FROM messages WHERE id = ANY($1) AND attach_image IS NOT NULL")
            .bind(&ids)
            .fetch_all(&st.db)
            .await?;
    let mut attached = attachments_for(st, &with).await?;
    for m in msgs {
        if let Some(list) = attached.remove(&m.id) {
            m.set_attachments(list);
        }
    }
    Ok(())
}

/// Anexos das mensagens dadas como (id, é imagem), na ordem do envio. O que foi para a Lixeira
/// aparece como "removido"; mensagem sem nenhuma linha (tudo apagado de vez) mostra um só removido.
pub async fn attachments_for(st: &AppState, with: &[(Id, bool)]) -> AppResult<HashMap<Id, Vec<Attachment>>> {
    if with.is_empty() {
        return Ok(HashMap::new());
    }
    let ids: Vec<i64> = with.iter().map(|w| w.0).collect();
    let rows: Vec<(i64, i64, String, String, i64, bool)> = sqlx::query_as(
        "SELECT message_id, id, name, mime, octet_length(data)::bigint, trashed_at IS NOT NULL FROM media \
         WHERE message_id = ANY($1) ORDER BY message_id, created_at, id",
    )
    .bind(&ids)
    .fetch_all(&st.db)
    .await?;
    let mut by_msg: HashMap<Id, Vec<Attachment>> = HashMap::new();
    for (mid, id, name, mime, size, trashed) in rows {
        let image = mime.starts_with("image/");
        let a = if trashed {
            Attachment { id: 0, name: String::new(), mime: String::new(), size: 0, image, removed: true }
        } else {
            Attachment { id, name, mime, size, image, removed: false }
        };
        by_msg.entry(mid).or_default().push(a);
    }
    Ok(with
        .iter()
        .map(|(mid, image)| {
            let list = by_msg.remove(mid).filter(|l| !l.is_empty()).unwrap_or_else(|| {
                vec![Attachment { id: 0, name: String::new(), mime: String::new(), size: 0, image: *image, removed: true }]
            });
            (*mid, list)
        })
        .collect())
}

/// Reenvia a mensagem a quem está no canal (o anexo saiu ou voltou).
async fn refresh_message(st: &AppState, mid: Id) -> AppResult<()> {
    let r = sqlx::query(
        "SELECT m.channel_id, c.guild_id, m.author_id, m.content, m.created_at, u.username, u.display_name, u.role, \
                (m.edited_at IS NOT NULL) AS edited, m.attach_image \
         FROM messages m JOIN channels c ON c.id = m.channel_id LEFT JOIN users u ON u.id = m.author_id WHERE m.id = $1",
    )
    .bind(mid)
    .fetch_optional(&st.db)
    .await?;
    let Some(r) = r else { return Ok(()) };
    let image: Option<bool> = r.get("attach_image");
    let list = match image {
        Some(image) => attachments_for(st, &[(mid, image)]).await?.remove(&mid).unwrap_or_default(),
        None => Vec::new(),
    };
    let removed = || "removido".to_string();
    let mut msg = Message {
        id: mid,
        channel_id: r.get("channel_id"),
        guild_id: r.get("guild_id"),
        author: User {
            id: r.get::<Option<i64>, _>("author_id").unwrap_or(0),
            username: r.get::<Option<String>, _>("username").unwrap_or_else(removed),
            display_name: r.get::<Option<String>, _>("display_name").unwrap_or_else(removed),
            role: Role::parse(r.get::<Option<String>, _>("role").as_deref().unwrap_or("member")),
            avatar: None,
        },
        content: r.get("content"),
        created_at: r.get("created_at"),
        edited: r.get("edited"),
        attachment: None,
        attachments: Vec::new(),
        reply_to: None,
        reactions: Vec::new(),
        pinned: false,
    };
    msg.set_attachments(list);
    publish_channel(st, msg.guild_id, msg.channel_id, &Event::MessageUpdate(msg.clone())).await;
    Ok(())
}

// ---------- chat ----------

async fn send_attachment(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    body: Bytes,
) -> AppResult<Json<Message>> {
    let gid = channel_guild(&st, cid, u.id).await?;
    require_view(&st, &u, cid).await?;
    crate::dm::require_unblocked(&st, cid).await?;
    let (meta, data) = unpack_upload(&body).ok_or(AppError::BadRequest("envio inválido"))?;
    if meta.len() > META_MAX {
        return Err(AppError::BadRequest("envio inválido"));
    }
    let meta: AttachMeta = serde_json::from_slice(meta).map_err(|_| AppError::BadRequest("envio inválido"))?;
    let content = meta.content.trim();
    if content.chars().count() > 4000 {
        return Err(AppError::BadRequest("mensagem maior que 4000 caracteres"));
    }
    let name = clean_file_name(&meta.name);
    let unlimited = perms_of(&st, &u).await?.contains(&Perm::IgnoreLimits);
    check_upload(&name, data.len(), unlimited).map_err(AppError::BadRequest)?;
    let image = image_mime(data);
    let mime = image.unwrap_or("application/octet-stream");
    let (mid, aid, now) = (st.ids.next(), st.ids.next(), now_ms());
    let origin = channel_label(&st, cid).await;

    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO messages (id, channel_id, author_id, content, created_at, attach_image) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(mid)
        .bind(cid)
        .bind(u.id)
        .bind(content)
        .bind(now)
        .bind(image.is_some())
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO media (id, kind, name, mime, data, owner_id, owner_name, origin, message_id, channel_id, created_at) \
         VALUES ($1,'chat',$2,$3,$4,$5,$6,$7,$8,$9,$10)",
    )
    .bind(aid)
    .bind(&name)
    .bind(mime)
    .bind(data) // sem cópia extra: o anexo pode ter 25 MB
    .bind(u.id)
    .bind(&u.username)
    .bind(&origin)
    .bind(mid)
    .bind(cid)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;

    let mut msg = Message {
        id: mid,
        channel_id: cid,
        guild_id: gid,
        author: u,
        content: content.to_string(),
        created_at: now,
        edited: false,
        attachment: None,
        attachments: Vec::new(),
        reply_to: None,
        reactions: Vec::new(),
        pinned: false,
    };
    msg.set_attachments(vec![Attachment { id: aid, name, mime: mime.into(), size: data.len() as i64, image: image.is_some(), removed: false }]);
    publish_channel(&st, gid, cid, &Event::MessageCreate(msg.clone())).await;
    Ok(Json(msg))
}

/// Envio de vários anexos numa mensagem só. Cada arquivo segue sozinho as regras de tamanho e tipo;
/// o que for recusado fica de fora e é devolvido em `rejected`, os outros vão.
async fn send_attachments(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(cid): Path<Id>,
    body: Bytes,
) -> AppResult<Json<AttachBatchResp>> {
    let gid = channel_guild(&st, cid, u.id).await?;
    require_view(&st, &u, cid).await?;
    crate::dm::require_unblocked(&st, cid).await?;
    let bad = || AppError::BadRequest("envio inválido");
    let (meta, data) = unpack_upload(&body).ok_or_else(bad)?;
    if meta.len() > META_MAX {
        return Err(bad());
    }
    let meta: AttachBatchMeta = serde_json::from_slice(meta).map_err(|_| bad())?;
    if meta.files.is_empty() || meta.files.len() > ATTACH_BATCH_MAX {
        return Err(AppError::BadRequest("até 10 arquivos por envio"));
    }
    // os tamanhos declarados têm de fechar com os bytes recebidos
    let total = meta.files.iter().try_fold(0usize, |t, f| t.checked_add(f.size)).ok_or_else(bad)?;
    if total != data.len() {
        return Err(bad());
    }
    let content = meta.content.trim();
    if content.chars().count() > 4000 {
        return Err(AppError::BadRequest("mensagem maior que 4000 caracteres"));
    }
    let unlimited = perms_of(&st, &u).await?.contains(&Perm::IgnoreLimits);

    let mut ok: Vec<(String, &[u8])> = Vec::new();
    let mut rejected = Vec::new();
    let mut rest = data;
    for f in &meta.files {
        let (bytes, tail) = rest.split_at(f.size);
        rest = tail;
        let name = clean_file_name(&f.name);
        match check_upload(&name, bytes.len(), unlimited) {
            Ok(()) => ok.push((name, bytes)),
            Err(why) => rejected.push(AttachRejected { name, reason: why.to_string() }),
        }
    }
    if ok.is_empty() {
        return Ok(Json(AttachBatchResp { message: None, rejected }));
    }

    let first_image = image_mime(ok[0].1).is_some();
    let (mid, now) = (st.ids.next(), now_ms());
    let origin = channel_label(&st, cid).await;
    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO messages (id, channel_id, author_id, content, created_at, attach_image) VALUES ($1,$2,$3,$4,$5,$6)")
        .bind(mid)
        .bind(cid)
        .bind(u.id)
        .bind(content)
        .bind(now)
        .bind(first_image)
        .execute(&mut *tx)
        .await?;
    let mut list = Vec::new();
    for (i, (name, bytes)) in ok.iter().enumerate() {
        let image = image_mime(bytes);
        let mime = image.unwrap_or("application/octet-stream");
        let aid = st.ids.next();
        // created_at cresce de 1 em 1 ms para manter a ordem do envio
        sqlx::query(
            "INSERT INTO media (id, kind, name, mime, data, owner_id, owner_name, origin, message_id, channel_id, created_at) \
             VALUES ($1,'chat',$2,$3,$4,$5,$6,$7,$8,$9,$10)",
        )
        .bind(aid)
        .bind(name)
        .bind(mime)
        .bind(*bytes)
        .bind(u.id)
        .bind(&u.username)
        .bind(&origin)
        .bind(mid)
        .bind(cid)
        .bind(now + i as i64)
        .execute(&mut *tx)
        .await?;
        list.push(Attachment { id: aid, name: name.clone(), mime: mime.into(), size: bytes.len() as i64, image: image.is_some(), removed: false });
    }
    tx.commit().await?;

    let mut msg = Message {
        id: mid,
        channel_id: cid,
        guild_id: gid,
        author: u,
        content: content.to_string(),
        created_at: now,
        edited: false,
        attachment: None,
        attachments: Vec::new(),
        reply_to: None,
        reactions: Vec::new(),
        pinned: false,
    };
    msg.set_attachments(list);
    publish_channel(&st, gid, cid, &Event::MessageCreate(msg.clone())).await;
    Ok(Json(AttachBatchResp { message: Some(msg), rejected }))
}

/// Bytes com o tipo certo; nunca como página (o navegador não executa nada daqui).
fn file_response(mime: String, data: Vec<u8>) -> Response {
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, "private, no-store".to_string()),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff".to_string()),
            (header::CONTENT_DISPOSITION, "attachment".to_string()),
        ],
        data,
    )
        .into_response()
}

async fn get_attachment(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<Response> {
    let r: Option<(i64,)> = sqlx::query_as(
        "SELECT m.channel_id FROM media a JOIN messages m ON m.id = a.message_id WHERE a.id = $1 AND a.trashed_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&st.db)
    .await?;
    let Some((cid,)) = r else { return Err(AppError::NotFound) };
    channel_guild(&st, cid, u.id).await?;
    require_view(&st, &u, cid).await?;
    let (mime, data): (String, Vec<u8>) =
        sqlx::query_as("SELECT mime, data FROM media WHERE id = $1").bind(id).fetch_one(&st.db).await?;
    Ok(file_response(mime, data))
}

// ---------- Galeria e Lixeira ----------

#[derive(serde::Deserialize)]
struct MediaQuery {
    #[serde(default)]
    trash: bool,
    /// Subaba: imagens ou outros arquivos.
    #[serde(default)]
    images: bool,
    #[serde(default)]
    page: i64,
    /// Origem: "chat", "avatar", "banner" ou "print". Vazio = todas. Vale para a lista inteira.
    #[serde(default)]
    kind: String,
}

/// Tudo que está em uso (anexos, fotos, banners e prints), no mesmo formato da Lixeira.
const LIVE: &str = "\
    SELECT 'media' AS source, id, kind, name, mime, octet_length(data)::bigint AS size, owner_name AS owner, origin, created_at AS at \
      FROM media WHERE trashed_at IS NULL \
    UNION ALL SELECT 'avatar', id, 'avatar', 'foto-de-' || username, sniff_image(avatar_img), octet_length(avatar_img)::bigint, username, 'Foto de perfil', avatar_at \
      FROM users WHERE avatar_img IS NOT NULL \
    UNION ALL SELECT 'banner', id, 'banner', 'banner-de-' || username, sniff_image(banner_img), octet_length(banner_img)::bigint, username, 'Banner de perfil', banner_at \
      FROM users WHERE banner_img IS NOT NULL \
    UNION ALL SELECT 'print', f.id, 'print', f.name, f.mime, octet_length(f.data)::bigint, i.author, 'Print de melhoria', f.created_at \
      FROM improvement_files f JOIN improvements i ON i.id = f.improvement_id";

const TRASHED: &str = "\
    SELECT 'media' AS source, id, kind, name, mime, octet_length(data)::bigint AS size, owner_name AS owner, origin, trashed_at AS at \
      FROM media WHERE trashed_at IS NOT NULL";

async fn list_media(State(st): State<AppState>, Auth(u): Auth, Query(q): Query<MediaQuery>) -> AppResult<Json<Vec<MediaItem>>> {
    require_tab(&st, &u, &[if q.trash { TAB_TRASH } else { TAB_GALLERY }]).await?;
    let from = if q.trash { TRASHED } else { LIVE };
    if !matches!(q.kind.as_str(), "" | "chat" | "avatar" | "banner" | "print") {
        return Err(AppError::BadRequest("origem inválida"));
    }
    let sql = format!(
        "SELECT * FROM ({from}) t WHERE (mime LIKE 'image/%') = $1 AND ($4 = '' OR kind = $4) \
         ORDER BY at DESC, id DESC, source LIMIT $2 OFFSET $3"
    );
    let rows = sqlx::query(&sql)
        .bind(q.images)
        .bind(PAGE)
        .bind(q.page.clamp(0, 100_000) * PAGE)
        .bind(&q.kind)
        .fetch_all(&st.db)
        .await?;
    Ok(Json(
        rows.into_iter()
            .map(|r| MediaItem {
                source: r.get("source"),
                id: r.get("id"),
                kind: r.get("kind"),
                name: r.get("name"),
                mime: r.get("mime"),
                size: r.get("size"),
                owner: r.get("owner"),
                origin: r.get("origin"),
                at: r.get("at"),
            })
            .collect(),
    ))
}

async fn get_media(State(st): State<AppState>, Auth(u): Auth, Path((source, id)): Path<(String, Id)>) -> AppResult<Response> {
    let row: Option<(String, Vec<u8>)> = match source.as_str() {
        "media" => {
            let r: Option<(bool,)> =
                sqlx::query_as("SELECT trashed_at IS NOT NULL FROM media WHERE id = $1").bind(id).fetch_optional(&st.db).await?;
            let trashed = r.is_some_and(|r| r.0);
            require_tab(&st, &u, &[if trashed { TAB_TRASH } else { TAB_GALLERY }]).await?;
            sqlx::query_as("SELECT mime, data FROM media WHERE id = $1").bind(id).fetch_optional(&st.db).await?
        }
        other => {
            require_tab(&st, &u, &[TAB_GALLERY]).await?;
            let sql = match other {
                "avatar" => "SELECT sniff_image(avatar_img), avatar_img FROM users WHERE id = $1 AND avatar_img IS NOT NULL",
                "banner" => "SELECT sniff_image(banner_img), banner_img FROM users WHERE id = $1 AND banner_img IS NOT NULL",
                "print" => "SELECT mime, data FROM improvement_files WHERE id = $1",
                _ => return Err(AppError::NotFound),
            };
            sqlx::query_as(sql).bind(id).fetch_optional(&st.db).await?
        }
    };
    let (mime, data) = row.ok_or(AppError::NotFound)?;
    Ok(file_response(mime, data))
}

/// Avisa os apps de que a foto ou o banner de alguém mudou.
async fn publish_profile(st: &AppState, uid: Id) -> AppResult<()> {
    let guilds: Vec<(i64,)> =
        sqlx::query_as("SELECT guild_id FROM guild_members WHERE user_id = $1").bind(uid).fetch_all(&st.db).await?;
    for (g,) in guilds {
        st.publish(g, None, &Event::ProfileUpdate { user_id: uid });
    }
    Ok(())
}

async fn trash_media(State(st): State<AppState>, Auth(u): Auth, Path((source, id)): Path<(String, Id)>) -> AppResult<StatusCode> {
    require_tab(&st, &u, &[TAB_GALLERY]).await?;
    let (name, detail) = match source.as_str() {
        "media" => {
            let r: Option<(String, String, String, Option<i64>)> = sqlx::query_as(
                "UPDATE media SET trashed_at = $2 WHERE id = $1 AND trashed_at IS NULL RETURNING name, owner_name, origin, message_id",
            )
            .bind(id)
            .bind(now_ms())
            .fetch_optional(&st.db)
            .await?;
            let (name, owner, origin, message) = r.ok_or(AppError::NotFound)?;
            if let Some(mid) = message {
                refresh_message(&st, mid).await?;
            }
            (name, format!("Enviado por @{owner} · {origin}"))
        }
        kind @ ("avatar" | "banner") => {
            let sql = if kind == "avatar" {
                "UPDATE users SET avatar_img = NULL WHERE id = $1 AND avatar_img IS NOT NULL RETURNING username"
            } else {
                "UPDATE users SET banner_img = NULL WHERE id = $1 AND banner_img IS NOT NULL RETURNING username"
            };
            let r: Option<(String,)> = sqlx::query_as(sql).bind(id).fetch_optional(&st.db).await?;
            let (owner,) = r.ok_or(AppError::NotFound)?;
            publish_profile(&st, id).await?;
            let what = if kind == "avatar" { "Foto de perfil" } else { "Banner de perfil" };
            (format!("{kind} de {owner}"), format!("{what} de @{owner}"))
        }
        "print" => {
            let r: Option<(String,)> =
                sqlx::query_as("DELETE FROM improvement_files WHERE id = $1 RETURNING name").bind(id).fetch_optional(&st.db).await?;
            (r.ok_or(AppError::NotFound)?.0, "Print de melhoria".to_string())
        }
        _ => return Err(AppError::NotFound),
    };
    audit::record(&st, Some(&u), "media_trash", &name, &detail).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Recupera da Lixeira. Anexo volta à mensagem (se ainda existir); foto ou banner volta ao perfil
/// só se a pessoa não tiver outra imagem no lugar; nos outros casos fica só na Galeria.
async fn restore_media(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<StatusCode> {
    require_tab(&st, &u, &[TAB_TRASH]).await?;
    let mut tx = st.db.begin().await?;
    let r: Option<(String, String, Option<i64>, Option<i64>, String)> = sqlx::query_as(
        "SELECT kind, name, owner_id, message_id, owner_name FROM media WHERE id = $1 AND trashed_at IS NOT NULL FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let (kind, name, owner_id, message, owner) = r.ok_or(AppError::NotFound)?;
    let back_to_profile = match (kind.as_str(), owner_id) {
        (k @ ("avatar" | "banner"), Some(uid)) => {
            let sql = if k == "avatar" {
                "UPDATE users SET avatar_img = (SELECT data FROM media WHERE id = $2) WHERE id = $1 AND avatar_img IS NULL"
            } else {
                "UPDATE users SET banner_img = (SELECT data FROM media WHERE id = $2) WHERE id = $1 AND banner_img IS NULL"
            };
            (sqlx::query(sql).bind(uid).bind(id).execute(&mut *tx).await?.rows_affected() > 0).then_some(uid)
        }
        _ => None,
    };
    let sql = if back_to_profile.is_some() {
        "DELETE FROM media WHERE id = $1" // voltou a estar em uso no perfil
    } else {
        "UPDATE media SET trashed_at = NULL WHERE id = $1"
    };
    sqlx::query(sql).bind(id).execute(&mut *tx).await?;
    tx.commit().await?;
    if let Some(uid) = back_to_profile {
        publish_profile(&st, uid).await?;
    }
    if let Some(mid) = message {
        refresh_message(&st, mid).await?;
    }
    audit::record(&st, Some(&u), "media_restore", &name, &format!("Enviado por @{owner}")).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Apaga de vez (os bytes saem do banco). Só o dono, e só o que já está na Lixeira.
async fn purge_media(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<StatusCode> {
    if u.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    let r: Option<(String, String, String)> =
        sqlx::query_as("DELETE FROM media WHERE id = $1 AND trashed_at IS NOT NULL RETURNING name, owner_name, origin")
            .bind(id)
            .fetch_optional(&st.db)
            .await?;
    let (name, owner, origin) = r.ok_or(AppError::NotFound)?;
    audit::record(&st, Some(&u), "media_purge", &name, &format!("Enviado por @{owner} · {origin}")).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(serde::Deserialize)]
struct EmptyTrashReq {
    password: String,
}

/// Esvazia a Lixeira inteira. Só o dono, e só com a senha dele (conferida aqui, no servidor).
async fn empty_trash(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<EmptyTrashReq>) -> AppResult<StatusCode> {
    if u.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    // senha errada várias vezes: espera, como no login
    let key = format!("trash:{}", u.id);
    if st.logins.key_blocked(&key, now_ms()) {
        return Err(AppError::TooMany("muitas tentativas erradas; espere alguns minutos"));
    }
    if !auth::verify_password(req.password, password_hash_of(&st, u.id).await?).await {
        st.logins.key_failed(&key, now_ms());
        audit::record(&st, Some(&u), "media_purge_all_fail", "Lixeira", "senha incorreta").await;
        return Err(AppError::BadRequest("a senha está incorreta"));
    }
    st.logins.key_succeeded(&key);
    let r = sqlx::query("DELETE FROM media WHERE trashed_at IS NOT NULL").execute(&st.db).await?;
    audit::record(&st, Some(&u), "media_purge_all", "Lixeira", &format!("{} itens apagados de vez", r.rows_affected())).await;
    Ok(StatusCode::NO_CONTENT)
}
