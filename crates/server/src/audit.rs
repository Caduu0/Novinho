//! Registro de auditoria: quem fez o quê. Nunca guarda senhas. Só edição e exclusão de mensagens
//! guardam o texto (`record_long`), para o painel de administração mostrar o antes e o depois.

use novinho_proto::User;

use crate::app::{now_ms, AppState};

fn cut(s: &str) -> String {
    s.chars().take(200).collect()
}

/// Grava uma entrada com detalhe longo (texto de mensagem apagada/editada, até 8000 caracteres).
pub async fn record_long(st: &AppState, actor: Option<&User>, action: &str, target: &str, detail: &str) {
    insert(st, actor, action, target, detail.chars().take(8000).collect()).await;
}

/// Grava uma entrada. Falha de gravação não derruba o handler (só vai para o stderr).
pub async fn record(st: &AppState, actor: Option<&User>, action: &str, target: &str, detail: &str) {
    insert(st, actor, action, target, cut(detail)).await;
}

async fn insert(st: &AppState, actor: Option<&User>, action: &str, target: &str, detail: String) {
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
    .bind(detail)
    .execute(&st.db)
    .await;
    if let Err(e) = r {
        eprintln!("audit_log: falha ao gravar '{action}': {e}");
    }
}
