//! Registro de auditoria: quem fez o quê. Nunca guarda senhas. Só edição e exclusão de mensagens
//! guardam o texto, para o painel de administração mostrar o antes e o depois.

use novinho_proto::{Perm, User};

use crate::app::{now_ms, AppState};

fn cut(s: &str) -> String {
    s.chars().take(200).collect()
}

/// Código de convite escondido: quem lê os logs sem poder criar convites não consegue usá-lo.
pub fn mask_code(code: &str) -> String {
    format!("{}•••", code.chars().take(3).collect::<String>())
}

/// Esconde endereços de e-mail de um texto, preservando o resto (menções "@fulano" continuam).
pub fn redact_emails(text: &str) -> String {
    let is_mail = |w: &str| w.split_once('@').is_some_and(|(user, domain)| !user.is_empty() && domain.contains('.'));
    let mut out = String::with_capacity(text.len());
    for piece in text.split_inclusive(char::is_whitespace) {
        let word = piece.trim_end_matches(char::is_whitespace);
        if is_mail(word) {
            out.push_str("(e-mail oculto)");
            out.push_str(&piece[word.len()..]);
        } else {
            out.push_str(piece);
        }
    }
    out
}

/// Grava uma entrada (detalhe até 8000 caracteres). Falha de gravação não derruba o handler.

pub async fn record(st: &AppState, actor: Option<&User>, action: &str, target: &str, detail: &str) {
    insert(st, actor, action, target, detail.chars().take(8000).collect()).await;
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

// ---------- detalhes legíveis (a 1ª linha é o resumo da tabela; o resto aparece em "Ver mais") ----------

/// "Campo: antes → depois", ou `None` se não mudou.
pub fn changed(field: &str, before: &str, after: &str) -> Option<String> {
    (before != after).then(|| format!("{field}: {before} → {after}"))
}

fn perm_labels(keys: &[String]) -> Vec<&'static str> {
    Perm::ALL.into_iter().filter(|p| keys.iter().any(|k| k == p.as_str())).map(Perm::label).collect()
}

fn bullets(title: &str, items: &[&str]) -> String {
    if items.is_empty() {
        format!("{title}: nenhuma")
    } else {
        format!("{title}:\n• {}", items.join("\n• "))
    }
}

/// Nome, cor e permissões de um cargo num instante.
#[derive(Clone)]
pub struct RoleSnap {
    pub name: String,
    pub color: String,
    pub perms: Vec<String>,
}

impl RoleSnap {
    pub fn new(name: &str, color: &str, perms: &[String]) -> Self {
        Self { name: name.to_string(), color: color.to_string(), perms: perms.to_vec() }
    }
}

pub fn role_snapshot(r: &RoleSnap) -> String {

    format!("Nome: {}\nCor: {}\n{}", r.name, r.color, bullets("Permissões", &perm_labels(&r.perms)))
}

/// O que `role_diff` devolve quando nada mudou (aí não se registra nada).
pub const NOTHING_CHANGED: &str = "Salvou sem mudar nada";

/// O que mudou num cargo: resumo, itens ativados/desativados e como era antes.

pub fn role_diff(old: &RoleSnap, new: &RoleSnap) -> String {
    let (before, after) = (perm_labels(&old.perms), perm_labels(&new.perms));
    let on: Vec<&str> = after.iter().copied().filter(|p| !before.contains(p)).collect();
    let off: Vec<&str> = before.iter().copied().filter(|p| !after.contains(p)).collect();
    let fields: Vec<String> =
        [changed("Nome", &old.name, &new.name), changed("Cor", &old.color, &new.color)].into_iter().flatten().collect();

    let mut summary = Vec::new();
    for (verb, list) in [("Ativou", &on), ("Desativou", &off)] {
        match list.len() {
            0 => {}
            1 => summary.push(format!("{verb}: {}", list[0])),
            n => summary.push(format!("{verb} {n} permissões")),
        }
    }
    summary.extend(fields.iter().cloned());
    if summary.is_empty() {
        return NOTHING_CHANGED.into();
    }

    let mut out = vec![summary.join(" · "), String::new()];
    if !on.is_empty() {
        out.push(bullets("Ativou", &on));
    }
    if !off.is_empty() {
        out.push(bullets("Desativou", &off));
    }
    out.extend(fields);
    out.push(String::new());
    out.push("ANTES".into());
    out.push(role_snapshot(old));
    out.push(String::new());
    out.push("DEPOIS".into());
    out.push(role_snapshot(new));
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(name: &str, perms: &[Perm]) -> RoleSnap {
        RoleSnap { name: name.into(), color: "#112233".into(), perms: perms.iter().map(|p| p.as_str().into()).collect() }
    }

    #[test]
    fn role_diff_lists_what_was_turned_on_and_off_and_how_it_was() {
        let d = role_diff(&snap("Admin", &[Perm::ViewLogs, Perm::MuteMembers]), &snap("Admin", &[Perm::ViewLogs, Perm::EditUsers]));
        assert_eq!(d.lines().next().unwrap(), "Ativou: Editar nome e e-mail de usuários · Desativou: Mutar microfone e fone de outras pessoas na call");
        assert!(d.contains("ANTES\nNome: Admin"));
        assert!(d.contains("DEPOIS\nNome: Admin"));
        let antes = d.split("ANTES").nth(1).unwrap().split("DEPOIS").next().unwrap();
        assert!(antes.contains("Mutar microfone") && !antes.contains("Editar nome"));
    }

    #[test]
    fn role_diff_counts_many_and_reports_rename() {
        let d = role_diff(&snap("A", &[]), &snap("B", &[Perm::ViewLogs, Perm::EditUsers]));
        assert_eq!(d.lines().next().unwrap(), "Ativou 2 permissões · Nome: A → B");
        assert_eq!(role_diff(&snap("A", &[]), &snap("A", &[])), "Salvou sem mudar nada");
    }

    #[test]
    fn invite_code_is_not_usable_after_masking() {
        let m = mask_code("AbCdEfGh12");
        assert_eq!(m, "AbC•••");
        assert!(!m.contains("dEfGh12"));
    }

    #[test]
    fn emails_are_hidden_but_the_rest_stays() {
        let t = redact_emails("E-mail: ana@x.com → bia@y.dev\n\nANTES\noi @ana");
        assert_eq!(t, "E-mail: (e-mail oculto) → (e-mail oculto)\n\nANTES\noi @ana");
    }

    #[test]
    fn changed_only_when_different() {

        assert_eq!(changed("Nome", "a", "a"), None);
        assert_eq!(changed("Nome", "a", "b").unwrap(), "Nome: a → b");
    }
}
