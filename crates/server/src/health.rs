//! Aba "Saúde do Sistema": o que roda sozinho, o espaço usado e quem recebe os avisos do sistema.

use std::{collections::HashMap, sync::Mutex, sync::OnceLock, time::Instant};

use axum::{extract::State, routing::get, Json, Router};
use novinho_proto::{RoutineStat, SystemHealth, TableStat};

use crate::api::require_tab;
use crate::app::{now_ms, AppResult, AppState};
use crate::auth::Auth;

pub fn router() -> Router<AppState> {
    Router::new().route("/admin/health", get(report)).route("/admin/health/notify", axum::routing::put(set_notify))
}

static BEATS: Mutex<Option<HashMap<&'static str, (i64, String)>>> = Mutex::new(None);
static STARTED: OnceLock<Instant> = OnceLock::new();

/// Chamado quando o servidor liga.
pub fn started() {
    let _ = STARTED.set(Instant::now());
}

/// Uma rotina avisa que acabou de dar certo.
pub fn beat(name: &'static str, detail: impl Into<String>) {
    BEATS.lock().unwrap().get_or_insert_with(HashMap::new).insert(name, (now_ms(), detail.into()));
}

/// (chave, nome, o que faz, de quanto em quanto tempo, atraso máximo aceito em ms)
const ROUTINES: [(&str, &str, &str, &str, i64); 2] = [
    ("db", "Vigia do banco de dados", "Confere se o banco responde e avisa os donos se ele ficar fora do ar.", "A cada 30 segundos", 3 * 60_000),
    ("temp", "Contas temporárias", "Apaga as contas criadas por convite temporário quando o tempo delas acaba.", "A cada minuto", 4 * 60_000),
];

pub fn routines_at(now: i64) -> Vec<RoutineStat> {
    let beats = BEATS.lock().unwrap();
    ROUTINES
        .iter()
        .map(|(key, name, desc, every, limit)| {
            let (last, detail) = beats.as_ref().and_then(|m| m.get(key)).cloned().unwrap_or((0, String::new()));
            RoutineStat {
                name: (*name).into(),
                desc: (*desc).into(),
                every: (*every).into(),
                last_ms: last,
                detail,
                // acabou de ligar: dá tempo da primeira rodada
                ok: last > 0 && now - last <= *limit || last == 0 && uptime_ms() < *limit,
            }
        })
        .collect()
}

fn uptime_ms() -> i64 {
    STARTED.get().map(|s| s.elapsed().as_millis() as i64).unwrap_or(0)
}

async fn report(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<SystemHealth>> {
    require_tab(&st, &u, &[9]).await?;
    let (db_bytes, db_tables): (i64, i64) = sqlx::query_as(
        "SELECT pg_database_size(current_database()), \
         (SELECT count(*) FROM pg_class c JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = 'public' AND c.relkind = 'r')",
    )
    .fetch_one(&st.db)
    .await?;
    let tables: Vec<(String, i64, i64)> = sqlx::query_as(
        "SELECT c.relname::text, GREATEST(c.reltuples, 0)::bigint, pg_total_relation_size(c.oid) FROM pg_class c \
         JOIN pg_namespace n ON n.oid = c.relnamespace WHERE n.nspname = 'public' AND c.relkind = 'r' \
         ORDER BY 3 DESC LIMIT 10",
    )
    .fetch_all(&st.db)
    .await?;
    let (notify_me,): (bool,) = sqlx::query_as("SELECT system_notify FROM users WHERE id = $1").bind(u.id).fetch_one(&st.db).await?;
    // cópia manual: o Dono supremo baixa o .zip e guarda fora da hospedagem
    let (last,): (Option<i64>,) = sqlx::query_as("SELECT max(ts) FROM audit_log WHERE action = 'backup_export'").fetch_one(&st.db).await?;
    let days = last.map(|t| (now_ms() - t) / 86_400_000);
    let backup = match days {
        Some(0) => "Último backup baixado hoje. Guarde o arquivo fora da hospedagem.".to_string(),
        Some(d) => format!("Último backup baixado há {d} dia(s). Não há cópia automática: baixe um novo de vez em quando."),
        None => "Nenhum backup baixado ainda e não há cópia automática. Se a hospedagem perder o disco, as mensagens se perdem.".to_string(),
    };
    Ok(Json(SystemHealth {
        version: env!("CARGO_PKG_VERSION").into(),
        uptime_s: uptime_ms() / 1000,
        routines: routines_at(now_ms()),
        backup,
        backup_ok: days.is_some_and(|d| d < 7),
        db_bytes,
        db_tables,
        tables: tables.into_iter().map(|(name, rows, bytes)| TableStat { name, rows, bytes }).collect(),
        notify_me,
        smtp: st.mailer.is_some(),
    }))
}

#[derive(serde::Deserialize)]
struct NotifyReq {
    on: bool,
}

async fn set_notify(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<NotifyReq>) -> AppResult<axum::http::StatusCode> {
    require_tab(&st, &u, &[9]).await?;
    sqlx::query("UPDATE users SET system_notify = $2 WHERE id = $1").bind(u.id).bind(req.on).execute(&st.db).await?;
    Ok(axum::http::StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_routine_that_never_ran_is_fine_only_right_after_start() {
        started();
        let r = routines_at(now_ms());
        assert!(r.iter().all(|x| x.ok && x.last_ms == 0));
        beat("db", "ok");
        let r = routines_at(now_ms());
        assert!(r[0].ok && r[0].last_ms > 0);
        // parou há muito tempo
        let r = routines_at(now_ms() + 10 * 60_000);
        assert!(!r[0].ok);
    }
}
