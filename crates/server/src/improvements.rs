//! Aba Melhorias do painel admin: o caderno de pedidos em lotes e os prints deles.

use axum::{
    extract::{Path, Query, State},
    http::StatusCode,
    response::IntoResponse,
    routing::{get, post},
    Json, Router,
};
use novinho_proto::*;

use crate::api::require_tab;
use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::Auth;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/admin/improvements", get(list_improvements).post(add_improvement))
        .route("/admin/improvements/close", post(close_improvements))
        .route("/admin/improvements/{id}/reopen", post(reopen_improvement))
        .route("/admin/improvements/{id}/files", post(add_improvement_file).layer(axum::extract::DefaultBodyLimit::max(7 * 1024 * 1024)))
        .route("/admin/improvements/{id}/files/{fid}", axum::routing::delete(delete_improvement_file))
        .route("/admin/improvement-files/{fid}", get(get_improvement_file))
        .route("/admin/improvements/{id}", axum::routing::delete(delete_improvement).put(update_improvement))
}

// ---------- melhorias (caderno de pedidos do painel admin, em lotes) ----------

const IMP_KINDS: [&str; 5] = ["bug", "melhoria", "urgente", "bug_urgente", "melhoria_urgente"];
const IMP_FILE_MAX: usize = 6 * 1024 * 1024;
const IMP_FILES_PER_ITEM: i64 = 12;

type ImpRow = (i64, String, String, Option<String>, Option<i32>, Option<i64>, String, i64, i64, i32);

fn clean_kind(k: &str) -> AppResult<String> {
    // "novo" e "visual" saíram na 0.8.7: viram melhoria (itens antigos e apps desatualizados)
    let k = match k.trim() {
        "" | "novo" | "visual" => "melhoria",
        k => k,
    };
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
        .map(|(id, body, kind, area, batch, sent_at, author, created_at, updated_at, removed_prints)| Improvement {
            removed_prints,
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

const IMP_COLS: &str = "id, body, kind, area, batch, sent_at, author, created_at, updated_at, removed_prints";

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
    // anota quantos prints cada pedido tinha, para a aba mostrar "Print removido"
    sqlx::query("UPDATE improvements i SET removed_prints = i.removed_prints + (SELECT count(*) FROM improvement_files f WHERE f.improvement_id = i.id)::int WHERE i.batch = $1")
        .bind(batch)
        .execute(&st.db)
        .await?;
    // os prints do lote vão para a Lixeira (o gatilho do banco guarda cada um lá antes de apagar)
    sqlx::query("DELETE FROM improvement_files WHERE improvement_id IN (SELECT id FROM improvements WHERE batch = $1)")
        .bind(batch)
        .execute(&st.db)
        .await?;
    audit::record(&st, Some(&u), "improvement_batch", &batch.to_string(), &format!("{} pedidos", r.rows_affected())).await;
    Ok(Json(CloseBatchResp { batch, count: r.rows_affected() as i64 }))
}

/// Devolve um pedido já enviado para o lote aberto.
async fn reopen_improvement(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<Json<Improvement>> {
    require_tab(&st, &u, &[6]).await?;
    let mut tx = st.db.begin().await?;
    let old: Option<(Option<i64>,)> =
        sqlx::query_as("SELECT sent_at FROM improvements WHERE id = $1 FOR UPDATE").bind(id).fetch_optional(&mut *tx).await?;
    let Some((sent_at,)) = old else { return Err(AppError::NotFound) };
    sqlx::query("UPDATE improvements SET batch = NULL, sent_at = NULL, updated_at = $2 WHERE id = $1")
        .bind(id)
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
    // voltam só os prints que saíram quando o lote foi concluído (o que a pessoa removeu antes fica na Lixeira);
    // a folga cobre a diferença entre o relógio da API e o do banco
    if let Some(sent_at) = sent_at {
        let prints: Vec<(i64,)> = sqlx::query_as("SELECT id FROM media WHERE print_of = $1 AND trashed_at >= $2 ORDER BY created_at, id")
            .bind(id)
            .bind(sent_at - 2000)
            .fetch_all(&mut *tx)
            .await?;
        for (trashed,) in prints {
            sqlx::query(
                "INSERT INTO improvement_files (id, improvement_id, name, mime, data, created_at)                  SELECT $1, $2, name, mime, data, created_at FROM media WHERE id = $3",
            )
            .bind(st.ids.next())
            .bind(id)
            .bind(trashed)
            .execute(&mut *tx)
            .await?;
            sqlx::query("DELETE FROM media WHERE id = $1").bind(trashed).execute(&mut *tx).await?;
            sqlx::query("UPDATE improvements SET removed_prints = greatest(removed_prints - 1, 0) WHERE id = $1").bind(id).execute(&mut *tx).await?;
        }
    }
    tx.commit().await?;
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
