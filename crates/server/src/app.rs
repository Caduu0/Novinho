use std::sync::{
    atomic::{AtomicI64, Ordering},
    Arc,
};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
    Json,
};
use novinho_proto::{ErrorResp, Event, Id};
use sqlx::PgPool;
use tokio::sync::broadcast;

/// 2026-01-01T00:00:00Z em ms.
const EPOCH_MS: i64 = 1_767_225_600_000;

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("relógio")
        .as_millis() as i64
}

/// Gerador de IDs snowflake monotônico (um processo só).
#[derive(Default)]
pub struct Ids(AtomicI64);

impl Ids {
    pub fn next(&self) -> Id {
        let base = (now_ms() - EPOCH_MS) << 20;
        let prev = self
            .0
            .try_update(Ordering::SeqCst, Ordering::SeqCst, |last| {
                Some(base.max(last + 1))
            })
            .expect("try_update sempre retorna Some");
        base.max(prev + 1)
    }
}

/// Evento já serializado em MessagePack, com roteamento por guild.
pub struct Outbound {
    pub guild_id: Id,
    /// Para MemberJoin: quem entrou (a conexão dela precisa assinar a guild).
    pub joined_user: Option<Id>,
    /// Se preenchido, vale só para as conexões desse usuário.
    pub to_user: Option<Id>,
    /// Com `to_user`: fecha a conexão depois de enviar.
    pub close: bool,
    /// Com `to_user`: a conexão desta sessão (hash do token) fica de fora.
    pub keep_session: Option<Vec<u8>>,
    /// Com `to_user`: vale só para a conexão desta sessão.
    pub only_session: Option<Vec<u8>>,
    /// Se preenchido, só estes usuários recebem (canal privado).
    pub only_users: Option<std::collections::HashSet<Id>>,
    pub bytes: Vec<u8>,
}

pub struct LiveKitCfg {
    pub url: String,
    pub api_key: String,
    pub api_secret: String,
}

#[derive(Clone)]
pub struct AppState {
    /// Trava de força bruta no login.
    pub logins: Arc<crate::limits::LoginGuard>,
    /// Segura avisos por e-mail repetidos.
    pub mails: Arc<crate::limits::MailThrottle>,

    pub livekit: Option<Arc<LiveKitCfg>>,
    /// SMTP configurado (convites e redefinição de senha por e-mail).
    pub mailer: Option<Arc<crate::mail::Mailer>>,
    /// Base dos links nos e-mails (PUBLIC_URL), sem barra final.
    pub public_url: String,
    pub db: PgPool,
    pub ids: Arc<Ids>,
    pub bus: broadcast::Sender<Arc<Outbound>>,
    pub presence: Arc<crate::presence::Presence>,
}

impl AppState {
    pub fn publish(&self, guild_id: Id, joined_user: Option<Id>, ev: &Event) {
        let bytes = rmp_serde::to_vec_named(ev).expect("serializar evento");
        // Sem assinantes não é erro.
        let _ = self.bus.send(Arc::new(Outbound {
            guild_id,
            joined_user,
            to_user: None,
            close: false,
            keep_session: None,
            only_session: None,
            only_users: None,
            bytes,
        }));
    }

    /// Publica só para `users` (eventos de canais privados).
    pub fn publish_to(&self, guild_id: Id, users: std::collections::HashSet<Id>, ev: &Event) {
        let bytes = rmp_serde::to_vec_named(ev).expect("serializar evento");
        let _ = self.bus.send(Arc::new(Outbound { guild_id, joined_user: None, to_user: None, close: false, keep_session: None, only_session: None, only_users: Some(users), bytes }));
    }

    /// Avisa e derruba todas as conexões abertas (de qualquer dispositivo) desse usuário.
    pub fn kick_user(&self, user_id: Id) {
        let bytes = rmp_serde::to_vec_named(&Event::SessionEnded).expect("serializar evento");
        let _ = self.bus.send(Arc::new(Outbound { guild_id: 0, joined_user: None, to_user: Some(user_id), close: true, keep_session: None, only_session: None, only_users: None, bytes }));
    }

    /// Como `kick_user`, menos a conexão da sessão `keep` (quem acabou de trocar a senha).
    pub fn kick_other_sessions(&self, user_id: Id, keep: Vec<u8>) {
        let bytes = rmp_serde::to_vec_named(&Event::SessionEnded).expect("serializar evento");
        let _ = self.bus.send(Arc::new(Outbound { guild_id: 0, joined_user: None, to_user: Some(user_id), close: true, keep_session: Some(keep), only_session: None, only_users: None, bytes }));
    }

    /// Derruba só a conexão de um aparelho (sessão encerrada pela própria pessoa).
    pub fn kick_session(&self, user_id: Id, session: Vec<u8>) {
        let bytes = rmp_serde::to_vec_named(&Event::SessionEnded).expect("serializar evento");
        let _ = self.bus.send(Arc::new(Outbound { guild_id: 0, joined_user: None, to_user: Some(user_id), close: true, keep_session: None, only_session: Some(session), only_users: None, bytes }));
    }

    /// Manda um evento só para as conexões de um usuário.
    pub fn send_to(&self, user_id: Id, ev: &Event) {
        let bytes = rmp_serde::to_vec_named(ev).expect("serializar evento");
        let _ = self.bus.send(Arc::new(Outbound { guild_id: 0, joined_user: None, to_user: Some(user_id), close: false, keep_session: None, only_session: None, only_users: None, bytes }));
    }
}

#[derive(Debug)]
pub enum AppError {
    BadRequest(&'static str),
    Unauthorized,
    Forbidden,
    NotFound,
    Conflict(&'static str),
    Unavailable(&'static str),
    TooMany(&'static str),
    Internal(String),
}

impl From<sqlx::Error> for AppError {
    fn from(e: sqlx::Error) -> Self {
        AppError::Internal(e.to_string())
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        let (status, msg) = match self {
            AppError::BadRequest(m) => (StatusCode::BAD_REQUEST, m.to_string()),
            AppError::Unauthorized => (StatusCode::UNAUTHORIZED, "não autenticado".into()),
            AppError::Forbidden => (StatusCode::FORBIDDEN, "sem permissão".into()),
            AppError::NotFound => (StatusCode::NOT_FOUND, "não encontrado".into()),
            AppError::Conflict(m) => (StatusCode::CONFLICT, m.to_string()),
            AppError::Unavailable(m) => (StatusCode::SERVICE_UNAVAILABLE, m.to_string()),
            AppError::TooMany(m) => (StatusCode::TOO_MANY_REQUESTS, m.to_string()),

            AppError::Internal(e) => {
                eprintln!("erro interno: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, "erro interno".into())
            }
        };
        (status, Json(ErrorResp { error: msg })).into_response()
    }
}

pub type AppResult<T> = Result<T, AppError>;
