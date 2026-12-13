//! Aparência da conta (para sincronizar entre PCs) e moldura da foto.
use axum::{
    body::Bytes,
    extract::{DefaultBodyLimit, Path, State},
    http::StatusCode,
    routing::{get, put},
    Json, Router,
};
use novinho_proto::{file_hash, valid_user_file, AvatarFrame, FrameReq, LookDto, Perm, UserFile, FRAMES, USER_FILE_MAX};

use crate::api::{require, roles_changed, valid_color};
use crate::app::{AppError, AppResult, AppState};
use crate::auth::Auth;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me/look", get(get_look).put(set_look))
        .route("/me/frame", put(set_frame))
        .route("/avatar-frames", get(frames))
        .route("/me/files", get(list_files))
        .route("/me/files/{name}", get(get_file).put(set_file).layer(DefaultBodyLimit::max(USER_FILE_MAX)))
}

async fn get_look(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<LookDto>> {
    let r: Option<(String,)> = sqlx::query_as("SELECT data FROM user_looks WHERE user_id = $1").bind(u.id).fetch_optional(&st.db).await?;
    Ok(Json(LookDto { data: r.map(|r| r.0).unwrap_or_default() }))
}

async fn set_look(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<LookDto>) -> AppResult<StatusCode> {
    if req.data.len() > 64 * 1024 {
        return Err(AppError::BadRequest("aparência grande demais"));
    }
    sqlx::query("INSERT INTO user_looks (user_id, data) VALUES ($1, $2) ON CONFLICT (user_id) DO UPDATE SET data = $2")
        .bind(u.id)
        .bind(&req.data)
        .execute(&st.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_files(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<UserFile>>> {
    let rows: Vec<(String, String)> = sqlx::query_as("SELECT name, hash FROM user_files WHERE user_id = $1").bind(u.id).fetch_all(&st.db).await?;
    Ok(Json(rows.into_iter().map(|(name, hash)| UserFile { name, hash }).collect()))
}

async fn get_file(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<Vec<u8>> {
    let r: Option<(Vec<u8>,)> = sqlx::query_as("SELECT data FROM user_files WHERE user_id = $1 AND name = $2")
        .bind(u.id)
        .bind(&name)
        .fetch_optional(&st.db)
        .await?;
    r.map(|r| r.0).ok_or(AppError::NotFound)
}

/// Corpo vazio marca como removido (os outros PCs apagam a cópia deles).
async fn set_file(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>, data: Bytes) -> AppResult<StatusCode> {
    if !valid_user_file(&name) {
        return Err(AppError::BadRequest("arquivo inválido"));
    }
    let (others,): (i64,) = sqlx::query_as("SELECT count(*) FROM user_files WHERE user_id = $1 AND name <> $2")
        .bind(u.id)
        .bind(&name)
        .fetch_one(&st.db)
        .await?;
    if others >= 60 {
        return Err(AppError::BadRequest("arquivos demais na conta"));
    }
    sqlx::query(
        "INSERT INTO user_files (user_id, name, hash, data) VALUES ($1, $2, $3, $4) \
         ON CONFLICT (user_id, name) DO UPDATE SET hash = $3, data = $4",
    )
    .bind(u.id)
    .bind(&name)
    .bind(file_hash(&data))
    .bind(data.as_ref())
    .execute(&st.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_frame(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<FrameReq>) -> AppResult<StatusCode> {
    if !(0..=FRAMES).contains(&req.frame) {
        return Err(AppError::BadRequest("moldura inválida"));
    }
    if req.color.as_deref().is_some_and(|c| !c.is_empty() && !valid_color(c)) {
        return Err(AppError::BadRequest("cor inválida"));
    }
    // moldura e foto quadrada são VIP; voltar ao simples qualquer um pode
    if req.frame != 0 || req.square == Some(true) {
        require(&st, &u, Perm::VipFrame).await.map_err(|_| AppError::BadRequest("moldura e foto quadrada são VIP"))?;
    }
    sqlx::query(
        "INSERT INTO user_looks (user_id, frame, frame_color, square) VALUES ($1, $2, COALESCE($3, ''), COALESCE($4, FALSE)) \
         ON CONFLICT (user_id) DO UPDATE SET frame = $2, frame_color = COALESCE($3, user_looks.frame_color), square = COALESCE($4, user_looks.square)",
    )
        .bind(u.id)
        .bind(req.frame as i16)
        .bind(req.color.as_deref())
        .bind(req.square)
        .execute(&st.db)
        .await?;
    roles_changed(&st).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn frames(State(st): State<AppState>, Auth(_u): Auth) -> AppResult<Json<Vec<AvatarFrame>>> {
    let rows: Vec<(String, i16, String, bool)> = sqlx::query_as(
        "SELECT u.username, l.frame, l.frame_color, l.square FROM user_looks l JOIN users u ON u.id = l.user_id WHERE l.frame > 0 OR l.square",
    )
    .fetch_all(&st.db)
    .await?;
    Ok(Json(rows.into_iter().map(|(username, frame, color, square)| AvatarFrame { username, frame: frame as i32, color, square }).collect()))
}
