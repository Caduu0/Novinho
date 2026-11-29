use argon2::{
    password_hash::{rand_core::OsRng, PasswordHash, PasswordHasher, PasswordVerifier, SaltString},
    Argon2,
};
use axum::{extract::FromRequestParts, http::request::Parts};
use novinho_proto::User;
use rand::RngCore;
use sha2::{Digest, Sha256};

use crate::app::{now_ms, AppError, AppResult, AppState};

pub fn new_token() -> String {
    let mut b = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut b);
    hex::encode(b)
}

pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

pub async fn hash_password(pw: String) -> AppResult<String> {
    tokio::task::spawn_blocking(move || {
        let salt = SaltString::generate(&mut OsRng);
        Argon2::default()
            .hash_password(pw.as_bytes(), &salt)
            .map(|h| h.to_string())
            .map_err(|e| AppError::Internal(e.to_string()))
    })
    .await
    .map_err(|e| AppError::Internal(e.to_string()))?
}

pub async fn verify_password(pw: String, hash: String) -> bool {
    tokio::task::spawn_blocking(move || {
        PasswordHash::new(&hash)
            .map(|h| Argon2::default().verify_password(pw.as_bytes(), &h).is_ok())
            .unwrap_or(false)
    })
    .await
    .unwrap_or(false)
}

/// Validade da sessão: 30 dias com "manter logado", 1 dia sem.
pub const REMEMBER_MS: i64 = 30 * 24 * 3600 * 1000;
pub const SHORT_MS: i64 = 24 * 3600 * 1000;

pub async fn create_session(state: &AppState, user_id: i64, remember: bool) -> AppResult<String> {
    let token = new_token();
    let now = now_ms();
    sqlx::query("INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ($1, $2, $3, $4)")
        .bind(token_hash(&token))
        .bind(user_id)
        .bind(now)
        .bind(now + if remember { REMEMBER_MS } else { SHORT_MS })
        .execute(&state.db)
        .await?;
    Ok(token)
}

pub async fn user_from_token(state: &AppState, token: &str) -> AppResult<User> {
    let row: Option<(i64, String, String, String)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.role FROM sessions s \
         JOIN users u ON u.id = s.user_id WHERE s.token_hash = $1 AND NOT u.disabled AND (s.expires_at IS NULL OR s.expires_at > $2)",
    )
    .bind(token_hash(token))
    .bind(now_ms())
    .fetch_optional(&state.db)
    .await?;
    row.map(|(id, username, display_name, role)| User {
        id,
        username,
        display_name,
        role: novinho_proto::Role::parse(&role),
        avatar: None,
    })
    .ok_or(AppError::Unauthorized)
}

pub fn bearer(headers: &axum::http::HeaderMap) -> Option<&str> {
    headers.get("authorization")?.to_str().ok()?.strip_prefix("Bearer ")
}

/// Extractor: `Authorization: Bearer <token>`.
pub struct Auth(pub User);

impl FromRequestParts<AppState> for Auth {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, AppError> {
        let token = bearer(&parts.headers).ok_or(AppError::Unauthorized)?;
        let user = user_from_token(state, token).await?;
        let ip = parts
            .extensions
            .get::<axum::extract::ConnectInfo<std::net::SocketAddr>>()
            .map(|c| crate::api::client_ip(&parts.headers, c.0));
        let device = crate::sessions::device_of(&parts.headers);
        // só informativo: se falhar, o pedido segue normal
        let _ = crate::sessions::touch(&state.db, &token_hash(token), ip.as_deref(), device.as_deref(), now_ms()).await;
        Ok(Auth(user))
    }
}
