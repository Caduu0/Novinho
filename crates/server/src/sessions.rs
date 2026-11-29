//! Dispositivos conectados: cada sessão é um aparelho. Só a própria pessoa vê e encerra os dela;
//! o IP e o nome do aparelho nunca saem para outra conta (nem para o registro dos administradores).

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode},
    routing::{delete, get, post},
    Json, Router,
};
use novinho_proto::{Id, SessionInfo, DEVICE_HEADER};
use sqlx::PgPool;

use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::{bearer, token_hash, user_from_token};

/// Com o aparelho em uso, a "última atividade" é regravada no máximo uma vez por este intervalo.
pub const TOUCH_EVERY_MS: i64 = 60 * 1000;
const DEVICE_MAX: usize = 80;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me/sessions", get(my_sessions))
        .route("/me/sessions/{id}", delete(end_session))
        .route("/me/sessions/end-others", post(end_other_sessions))
        .route("/auth/logout", post(logout))
}

/// O nome que o app manda: só letras comuns e curto (vai para a tela da própria pessoa).
pub fn clean_device(raw: &str) -> Option<String> {
    let s: String = raw.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(DEVICE_MAX).collect();
    let s = s.trim();
    (!s.is_empty()).then(|| s.to_string())
}

pub fn device_of(headers: &HeaderMap) -> Option<String> {
    headers.get(DEVICE_HEADER).and_then(|v| v.to_str().ok()).and_then(clean_device)
}

/// Anota que a sessão foi usada agora. O que vier vazio não apaga o que já se sabia.
pub async fn touch(db: &PgPool, session: &[u8], ip: Option<&str>, device: Option<&str>, now: i64) -> sqlx::Result<()> {
    sqlx::query(
        "UPDATE sessions SET last_seen = $2, ip = COALESCE($3, ip), device = COALESCE($4, device) \
         WHERE token_hash = $1 AND (last_seen IS NULL OR last_seen < $2 - $5 \
           OR ($3::text IS NOT NULL AND ip IS DISTINCT FROM $3) \
           OR ($4::text IS NOT NULL AND device IS DISTINCT FROM $4))",
    )
    .bind(session)
    .bind(now)
    .bind(ip)
    .bind(device)
    .bind(TOUCH_EVERY_MS)
    .execute(db)
    .await?;
    Ok(())
}

/// Os aparelhos ainda válidos da conta: o atual primeiro, depois os usados mais recentemente.
pub async fn list(db: &PgPool, user_id: Id, current: &[u8], now: i64) -> sqlx::Result<Vec<SessionInfo>> {
    type Row = (i64, Option<String>, Option<String>, i64, Option<i64>, Option<i64>, bool);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT id, device, ip, created_at, last_seen, expires_at, token_hash = $2 FROM sessions \
         WHERE user_id = $1 AND (expires_at IS NULL OR expires_at > $3) \
         ORDER BY (token_hash = $2) DESC, COALESCE(last_seen, created_at) DESC, id DESC",
    )
    .bind(user_id)
    .bind(current)
    .bind(now)
    .fetch_all(db)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(id, device, ip, created_at, last_seen, expires_at, is_current)| SessionInfo {
            id,
            device: device.unwrap_or_default(),
            ip: ip.unwrap_or_default(),
            created_at,
            last_seen,
            // "manter conectado" é a sessão longa (as antigas, sem validade, também)
            remember: expires_at.is_none_or(|e| e - created_at > crate::auth::SHORT_MS),
            current: is_current,
        })
        .collect())
}

#[derive(Debug, PartialEq)]
pub enum EndOne {
    /// Encerrada; devolve a sessão para derrubar a conexão dela.
    Ended(Vec<u8>),
    /// Não existe nesta conta (inclusive quando é de outra pessoa).
    NotMine,
    /// É o aparelho de onde o pedido veio: esse se encerra com "Sair".
    Current,
}

pub async fn end_one(db: &PgPool, user_id: Id, id: Id, current: &[u8]) -> sqlx::Result<EndOne> {
    let found: Option<(Vec<u8>,)> = sqlx::query_as("SELECT token_hash FROM sessions WHERE id = $1 AND user_id = $2")
        .bind(id)
        .bind(user_id)
        .fetch_optional(db)
        .await?;
    let Some((session,)) = found else { return Ok(EndOne::NotMine) };
    if session == current {
        return Ok(EndOne::Current);
    }
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1 AND user_id = $2").bind(&session).bind(user_id).execute(db).await?;
    Ok(EndOne::Ended(session))
}

/// Encerra todos os aparelhos da conta, menos o atual. Devolve quantos eram.
pub async fn end_others(db: &PgPool, user_id: Id, current: &[u8]) -> sqlx::Result<u64> {
    let r = sqlx::query("DELETE FROM sessions WHERE user_id = $1 AND token_hash <> $2").bind(user_id).bind(current).execute(db).await?;
    // quem estava no meio de um login (2ª etapa) também recomeça
    sqlx::query("DELETE FROM mfa_tickets WHERE user_id = $1").bind(user_id).execute(db).await?;
    Ok(r.rows_affected())
}

/// A conta e a sessão de quem está pedindo.
async fn who(st: &AppState, headers: &HeaderMap) -> AppResult<(novinho_proto::User, Vec<u8>)> {
    let token = bearer(headers).ok_or(AppError::Unauthorized)?;
    let user = user_from_token(st, token).await?;
    Ok((user, token_hash(token)))
}

async fn my_sessions(State(st): State<AppState>, crate::auth::Auth(_): crate::auth::Auth, headers: HeaderMap) -> AppResult<Json<Vec<SessionInfo>>> {
    let (u, current) = who(&st, &headers).await?;
    Ok(Json(list(&st.db, u.id, &current, now_ms()).await?))
}

async fn end_session(State(st): State<AppState>, headers: HeaderMap, Path(id): Path<Id>) -> AppResult<StatusCode> {
    let (u, current) = who(&st, &headers).await?;
    match end_one(&st.db, u.id, id, &current).await? {
        EndOne::NotMine => Err(AppError::NotFound),
        EndOne::Current => Err(AppError::BadRequest("este é o aparelho que você está usando: para sair dele, use \"Sair\"")),
        EndOne::Ended(session) => {
            st.kick_session(u.id, session);
            audit::record(&st, Some(&u), "session_end", &u.username, "").await;
            Ok(StatusCode::NO_CONTENT)
        }
    }
}

async fn end_other_sessions(State(st): State<AppState>, headers: HeaderMap) -> AppResult<StatusCode> {
    let (u, current) = who(&st, &headers).await?;
    let ended = end_others(&st.db, u.id, &current).await?;
    st.kick_other_sessions(u.id, current);
    if ended > 0 {
        audit::record(&st, Some(&u), "session_end_others", &u.username, &format!("{ended} aparelho(s)")).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// "Sair" no app: a sessão deixa de valer no servidor (e some da lista de aparelhos).
async fn logout(State(st): State<AppState>, headers: HeaderMap) -> AppResult<StatusCode> {
    let (u, current) = who(&st, &headers).await?;
    sqlx::query("DELETE FROM sessions WHERE token_hash = $1 AND user_id = $2").bind(&current).bind(u.id).execute(&st.db).await?;
    st.kick_session(u.id, current);
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nome_do_aparelho_e_limpo() {
        assert_eq!(clean_device("Novinho no Windows - PC-DA-ANA"), Some("Novinho no Windows - PC-DA-ANA".into()));
        assert_eq!(clean_device("  a\r\n\tb\u{7}  "), Some("ab".into()));
        assert_eq!(clean_device("   "), None);
        assert_eq!(clean_device(&"x".repeat(500)).unwrap().len(), DEVICE_MAX);
    }

    /// Precisa de um Postgres de teste: defina `NOVINHO_TEST_DATABASE_URL` apontando para um banco
    /// VAZIO e descartável. Sem a variável (como no GitHub) o teste só avisa e passa.
    #[tokio::test]
    async fn listar_encerrar_e_nunca_mexer_no_aparelho_de_outra_conta() {
        let Ok(url) = std::env::var("NOVINHO_TEST_DATABASE_URL") else {
            eprintln!("PULADO: sem NOVINHO_TEST_DATABASE_URL (teste com banco de verdade)");
            return;
        };
        let db = sqlx::postgres::PgPoolOptions::new().max_connections(2).connect(&url).await.expect("banco de teste");
        sqlx::migrate!("./migrations").run(&db).await.expect("migrações");
        for (id, name) in [(1i64, "ana"), (2, "bia")] {
            sqlx::query("INSERT INTO users (id, username, display_name, password_hash, created_at) VALUES ($1,$2,$2,'x',0) ON CONFLICT DO NOTHING")
                .bind(id)
                .bind(name)
                .execute(&db)
                .await
                .expect("conta de teste");
        }
        sqlx::query("DELETE FROM sessions").execute(&db).await.unwrap();
        let now = 1_000_000_000i64;
        let long = now + crate::auth::REMEMBER_MS;
        // ana: três aparelhos válidos e um vencido; bia: um
        let rows: [(&[u8], i64, i64, Option<i64>); 5] = [
            (b"ana-pc", 1, now - 3000, Some(long)),
            (b"ana-note", 1, now - 2000, Some(now - 2000 + crate::auth::SHORT_MS)),
            (b"ana-velho", 1, now - 1000, None),
            (b"ana-vencido", 1, now - 5000, Some(now - 1)),
            (b"bia-pc", 2, now - 1000, Some(long)),
        ];
        for (hash, user, created, expires) in rows {
            sqlx::query("INSERT INTO sessions (token_hash, user_id, created_at, expires_at) VALUES ($1,$2,$3,$4)")
                .bind(hash)
                .bind(user)
                .bind(created)
                .bind(expires)
                .execute(&db)
                .await
                .unwrap();
        }
        touch(&db, b"ana-note", Some("10.0.0.2"), Some("Novinho no Windows"), now).await.unwrap();

        // listar: só os da conta, o atual primeiro, sem o vencido
        let ana = list(&db, 1, b"ana-pc", now).await.unwrap();
        assert_eq!(ana.len(), 3);
        assert!(ana[0].current && ana[0].remember && ana.iter().filter(|s| s.current).count() == 1);
        assert_eq!((ana[1].ip.as_str(), ana[1].device.as_str(), ana[1].remember), ("10.0.0.2", "Novinho no Windows", false));
        assert!(ana[2].remember && ana[2].device.is_empty(), "sessão antiga, sem validade");
        let bia = list(&db, 2, b"bia-pc", now).await.unwrap();
        assert_eq!(bia.len(), 1);
        assert!(bia[0].ip.is_empty(), "o IP da ana não aparece para a bia");

        // não encerra o de outra conta, nem o atual
        assert_eq!(end_one(&db, 2, ana[1].id, b"bia-pc").await.unwrap(), EndOne::NotMine);
        assert_eq!(end_one(&db, 1, bia[0].id, b"ana-pc").await.unwrap(), EndOne::NotMine);
        assert_eq!(end_one(&db, 1, ana[0].id, b"ana-pc").await.unwrap(), EndOne::Current);
        assert_eq!(list(&db, 1, b"ana-pc", now).await.unwrap().len(), 3);

        // encerra um
        assert_eq!(end_one(&db, 1, ana[1].id, b"ana-pc").await.unwrap(), EndOne::Ended(b"ana-note".to_vec()));
        assert_eq!(list(&db, 1, b"ana-pc", now).await.unwrap().len(), 2);

        // encerra os outros: sobra só o atual, e a bia continua
        assert_eq!(end_others(&db, 1, b"ana-pc").await.unwrap(), 2, "o antigo e o vencido");
        let ana = list(&db, 1, b"ana-pc", now).await.unwrap();
        assert!(ana.len() == 1 && ana[0].current);
        assert_eq!(list(&db, 2, b"bia-pc", now).await.unwrap().len(), 1);

        // "última atividade": não regrava toda hora, mas regrava quando o endereço muda
        let seen = |ip: &'static str, at: i64| {
            let db = db.clone();
            async move {
                touch(&db, b"ana-pc", Some(ip), None, at).await.unwrap();
                list(&db, 1, b"ana-pc", at).await.unwrap().remove(0)
            }
        };
        assert_eq!(seen("10.0.0.1", now).await.last_seen, Some(now));
        assert_eq!(seen("10.0.0.1", now + 1000).await.last_seen, Some(now));
        assert_eq!(seen("10.0.0.9", now + 2000).await.ip, "10.0.0.9");
        assert_eq!(seen("10.0.0.9", now + 2000 + TOUCH_EVERY_MS + 1).await.last_seen, Some(now + 2000 + TOUCH_EVERY_MS + 1));
    }
}
