//! Links de convite: `https://host/invite/{código}` e `novinho://invite/{código}`.

/// Link para compartilhar (abre a página web do servidor).
pub fn invite_link(base: &str, code: &str) -> String {
    format!("{}/invite/{}", base.trim_end_matches('/'), code)
}

/// Extrai o código de um link `novinho://invite/…` ou `http(s)://…/invite/…`.
/// Também aceita o código puro. Devolve `None` se não parecer um convite.
pub fn parse_invite_link(s: &str) -> Option<String> {
    let s = s.trim().trim_matches('"');
    let rest = if let Some(r) = s.strip_prefix("novinho://") {
        r.strip_prefix("invite/")?
    } else if s.starts_with("http://") || s.starts_with("https://") {
        s.split_once("/invite/")?.1
    } else {
        s
    };
    let code = rest.split(['/', '?', '#']).next()?;
    let ok = !code.is_empty() && code.len() <= 32 && code.chars().all(|c| c.is_ascii_alphanumeric());
    ok.then(|| code.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn link_has_no_double_slash() {
        assert_eq!(invite_link("https://x.com/", "abc"), "https://x.com/invite/abc");
        assert_eq!(invite_link("https://x.com", "abc"), "https://x.com/invite/abc");
    }

    #[test]
    fn parses_protocol_and_web_links() {
        assert_eq!(parse_invite_link("novinho://invite/AbC123"), Some("AbC123".into()));
        assert_eq!(parse_invite_link("novinho://invite/AbC123/"), Some("AbC123".into()));
        assert_eq!(parse_invite_link("  \"novinho://invite/AbC123\" "), Some("AbC123".into()));
        assert_eq!(parse_invite_link("https://novinho.caduu.com.br/invite/AbC123?x=1"), Some("AbC123".into()));
        assert_eq!(parse_invite_link("http://127.0.0.1:8080/invite/zz9"), Some("zz9".into()));
        assert_eq!(parse_invite_link("AbC123"), Some("AbC123".into()));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(parse_invite_link(""), None);
        assert_eq!(parse_invite_link("novinho://other/abc"), None);
        assert_eq!(parse_invite_link("novinho://invite/"), None);
        assert_eq!(parse_invite_link("https://x.com/other/abc"), None);
        assert_eq!(parse_invite_link("a b"), None);
        assert_eq!(parse_invite_link("../../etc"), None);
        assert_eq!(parse_invite_link(&"a".repeat(40)), None);
    }
}
