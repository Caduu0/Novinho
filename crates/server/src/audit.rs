//! Registro de auditoria: quem fez o quê. Nunca guarda conteúdo de mensagens nem senhas.

use novinho_proto::User;

use crate::app::{now_ms, AppState};

fn cut(s: &str) -> String {
    s.chars().take(200).collect()
}

/// Grava uma entrada. Falha de gravação não derruba o handler (só vai para o stderr).
pub async fn record(st: &AppState, actor: Option<&User>, action: &str, target: &str, detail: &str) {
    let (actor_id, actor_name) = match actor {
        Some(u) => (Some(u.id), u.username.clone()),
        None => (None, "—".to_string()),
    };
    let r = sqlx::query(
        "INSERT INTO audit_log (id, ts, actor_id, actor_name, action, target, detail) \
         VALUES ($1,$2,$3,$4,$5,$6,$7)",
    )
    .bind(st.ids.next())
    .bind(now_ms())
    .bind(actor_id)
    .bind(actor_name)
    .bind(action)
    .bind(cut(target))
    .bind(cut(detail))
    .execute(&st.db)
    .await;
    if let Err(e) = r {
        eprintln!("audit_log: falha ao gravar '{action}': {e}");
    }
}
