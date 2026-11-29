//! Formatação de texto: **negrito**, *itálico* e __sublinhado__.
//!
//! O texto continua sendo guardado como foi digitado (com os símbolos); só a tela mostra formatado.
//! Símbolo sem par, com espaço colado ou dentro de um link fica como texto comum.

/// Um pedaço de texto com a mesma formatação.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub underline: bool,
}

impl Run {
    fn is_plain(&self) -> bool {
        !self.bold && !self.italic && !self.underline
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Bold,
    Italic,
    Underline,
}

impl Kind {
    pub fn marker(self) -> &'static str {
        match self {
            Kind::Bold => "**",
            Kind::Italic => "*",
            Kind::Underline => "__",
        }
    }
    /// 0 negrito, 1 itálico, 2 sublinhado (como a interface chama).
    pub fn from_index(i: i32) -> Option<Kind> {
        match i {
            0 => Some(Kind::Bold),
            1 => Some(Kind::Italic),
            2 => Some(Kind::Underline),
            _ => None,
        }
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// O endereço que começa aqui (sem `*` ou `_` colados no fim, que podem ser o fechamento).
fn url_at(s: &str) -> Option<usize> {
    let lower = s.get(..8.min(s.len()))?.to_ascii_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("http://")) {
        return None;
    }
    let word = s.split_whitespace().next()?;
    let url = crate::extras::first_url(word)?;
    if !word.starts_with(url.as_str()) {
        return None;
    }
    let url = url.trim_end_matches(['*', '_']);
    (url.len() > "https://".len()).then_some(url.len())
}

/// Procura o símbolo que fecha, a partir de `from`. Devolve a posição dele.
fn find_close(s: &str, from: usize, m: &str) -> Option<usize> {
    let mut i = from;
    while i < s.len() {
        if let Some(n) = url_at(&s[i..]) {
            i += n;
            continue;
        }
        let rest = &s[i..];
        let c = rest.chars().next()?;
        if rest.starts_with(m) {
            let prev = s[..i].chars().next_back();
            let after = &s[i + m.len()..];
            let ok_prev = prev.is_some_and(|p| !p.is_whitespace()) && i > from;
            let next = after.chars().next();
            let ok = match m {
                // um * sozinho (os de ** ou *** são de outro símbolo)
                "*" => ok_prev && prev != Some('*') && next != Some('*') && next.is_none_or(|n| !is_word(n)),
                "__" => ok_prev && next.is_none_or(|n| !is_word(n)),
                _ => ok_prev,
            };
            if ok {
                return Some(i);
            }
            // pula o grupo inteiro de * para não pegar um pedaço dele
            if m == "*" && c == '*' {
                i += rest.chars().take_while(|c| *c == '*').count();
                continue;
            }
        }
        i += c.len_utf8();
    }
    None
}

fn push(out: &mut Vec<Run>, text: &str, b: bool, i: bool, u: bool) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if last.bold == b && last.italic == i && last.underline == u {
            last.text.push_str(text);
            return;
        }
    }
    out.push(Run { text: text.to_string(), bold: b, italic: i, underline: u });
}

fn walk(s: &str, b: bool, i: bool, u: bool, out: &mut Vec<Run>) {
    let mut plain = String::new();
    let mut pos = 0;
    while pos < s.len() {
        let rest = &s[pos..];
        if let Some(n) = url_at(rest) {
            plain.push_str(&rest[..n]);
            pos += n;
            continue;
        }
        let prev = s[..pos].chars().next_back();
        // do mais longo para o mais curto: *** (negrito+itálico), **, __, *
        let mut hit: Option<(&str, usize, usize)> = None; // (símbolo de fechar, tamanho do que abre, posição do fecho)
        for (open, close) in [("***", "***"), ("**", "**"), ("__", "__"), ("*", "*")] {
            if !rest.starts_with(open) {
                continue;
            }
            let after = &rest[open.len()..];
            let next = after.chars().next();
            if next.is_none_or(|n| n.is_whitespace()) {
                continue;
            }
            // * e __ não valem no meio de uma palavra (snake_case, 2*3*4, __init__)
            if matches!(open, "*" | "__") && prev.is_some_and(is_word) {
                continue;
            }
            if open == "*" && next == Some('*') {
                continue;
            }
            if let Some(c) = find_close(s, pos + open.len(), close) {
                hit = Some((close, open.len(), c));
                break;
            }
        }
        match hit {
            Some((m, len, close)) => {
                push(out, &plain, b, i, u);
                plain.clear();
                let inner = &s[pos + len..close];
                match m {
                    "***" => walk(inner, true, true, u, out),
                    "**" => walk(inner, true, i, u, out),
                    "__" => walk(inner, b, i, true, out),
                    _ => walk(inner, b, true, u, out),
                }
                pos = close + m.len();
            }
            None => {
                let c = rest.chars().next().unwrap();
                plain.push(c);
                pos += c.len_utf8();
            }
        }
    }
    push(out, &plain, b, i, u);
}

/// Separa o texto em pedaços com a formatação de cada um (sem os símbolos).
pub fn parse(text: &str) -> Vec<Run> {
    let mut out = Vec::new();
    walk(text, false, false, false, &mut out);
    out
}

/// O texto tem alguma formatação?
pub fn has_format(text: &str) -> bool {
    text.contains(['*', '_']) && parse(text).iter().any(|r| !r.is_plain())
}

/// O texto sem os símbolos (para prévias, avisos etc.).
pub fn strip(text: &str) -> String {
    if !text.contains(['*', '_']) {
        return text.to_string();
    }
    parse(text).into_iter().map(|r| r.text).collect()
}

/// Barra invertida antes de toda pontuação, para o texto aparecer exatamente como foi digitado.
fn escape(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\\n"),
            c if c.is_ascii_punctuation() => {
                out.push('\\');
                out.push(c);
            }
            c => out.push(c),
        }
    }
}

/// Texto no formato que o componente de texto formatado do Slint entende.
pub fn to_markdown(runs: &[Run]) -> String {
    let mut out = String::new();
    for r in runs {
        // espaços nas pontas ficam fora dos símbolos, senão o símbolo não fecha
        let body = r.text.trim_matches([' ', '\t']);
        if body.is_empty() {
            out.push_str(&r.text);
            continue;
        }
        let lead = &r.text[..r.text.len() - r.text.trim_start_matches([' ', '\t']).len()];
        let trail = &r.text[r.text.trim_end_matches([' ', '\t']).len()..];
        out.push_str(lead);
        if r.underline {
            out.push_str("<u>");
        }
        if r.bold {
            out.push_str("**");
        }
        if r.italic {
            out.push('*');
        }
        escape(body, &mut out);
        if r.italic {
            out.push('*');
        }
        if r.bold {
            out.push_str("**");
        }
        if r.underline {
            out.push_str("</u>");
        }
        out.push_str(trail);
    }
    out
}

/// Texto formatado pronto para a tela.
pub fn styled(runs: &[Run]) -> slint::StyledText {
    let plain: String = runs.iter().map(|r| r.text.as_str()).collect();
    slint::StyledText::from_markdown(&to_markdown(runs)).unwrap_or_else(|_| slint::StyledText::from_plain_text(&plain))
}

/// Liga os cálculos do Ctrl+B / Ctrl+I / Ctrl+U e dos botões B I U.
pub fn wire(window: &crate::MainWindow) {
    use slint::ComponentHandle;
    window.global::<crate::Fmt>().on_apply(|text, anchor, cursor, kind| {
        let (t, a, c) = match Kind::from_index(kind) {
            Some(k) => toggle(text.as_str(), anchor.max(0) as usize, cursor.max(0) as usize, k),
            None => (text.to_string(), anchor.max(0) as usize, cursor.max(0) as usize),
        };
        crate::FmtOut { text: t.into(), anchor: a as i32, cursor: c as i32 }
    });
}

/// Liga ou desliga a formatação na seleção (posições em bytes). Sem seleção, abre o par e deixa o cursor no meio.
/// Devolve (texto novo, âncora, cursor).
pub fn toggle(text: &str, anchor: usize, cursor: usize, kind: Kind) -> (String, usize, usize) {
    let m = kind.marker();
    let lo = anchor.min(cursor).min(text.len());
    let hi = anchor.max(cursor).min(text.len());
    let (lo, hi) = (floor(text, lo), floor(text, hi));
    // seleção já embrulhada pelos símbolos (de fora ou de dentro)? então tira
    if lo >= m.len() && text[..lo].ends_with(m) && text[hi..].starts_with(m) && lo != hi {
        let mut s = String::with_capacity(text.len());
        s.push_str(&text[..lo - m.len()]);
        s.push_str(&text[lo..hi]);
        s.push_str(&text[hi + m.len()..]);
        return (s, lo - m.len(), hi - m.len());
    }
    if hi - lo > 2 * m.len() && text[lo..hi].starts_with(m) && text[lo..hi].ends_with(m) {
        let mut s = String::with_capacity(text.len());
        s.push_str(&text[..lo]);
        s.push_str(&text[lo + m.len()..hi - m.len()]);
        s.push_str(&text[hi..]);
        return (s, lo, hi - 2 * m.len());
    }
    // a seleção já tem esse símbolo no meio: tira todos (evita negrito dentro de negrito)
    if m != "*" && lo != hi && text[lo..hi].contains(m) {
        let inner = text[lo..hi].replace(m, "");
        let n = inner.len();
        return (format!("{}{}{}", &text[..lo], inner, &text[hi..]), lo, lo + n);
    }
    // espaços nas pontas da seleção ficam de fora (símbolo colado em espaço não funciona)
    let sel = &text[lo..hi];
    let lead = sel.len() - sel.trim_start().len();
    let trail = sel.len() - sel.trim_end().len();
    let (a, b) = if lead == sel.len() { (lo, hi) } else { (lo + lead, hi - trail) };
    let mut s = String::with_capacity(text.len() + 2 * m.len());
    s.push_str(&text[..a]);
    s.push_str(m);
    s.push_str(&text[a..b]);
    s.push_str(m);
    s.push_str(&text[b..]);
    if a == b {
        // sem seleção: cursor entre os símbolos
        (s, a + m.len(), a + m.len())
    } else {
        (s, a + m.len(), b + m.len())
    }
}

fn floor(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(text: &str, b: bool, i: bool, u: bool) -> Run {
        Run { text: text.into(), bold: b, italic: i, underline: u }
    }

    #[test]
    fn basico() {
        assert_eq!(parse("oi **tudo** bem"), vec![r("oi ", false, false, false), r("tudo", true, false, false), r(" bem", false, false, false)]);
        assert_eq!(parse("*a* e __b__"), vec![r("a", false, true, false), r(" e ", false, false, false), r("b", false, false, true)]);
    }

    #[test]
    fn aninhado() {
        assert_eq!(parse("**a *b* c**"), vec![r("a ", true, false, false), r("b", true, true, false), r(" c", true, false, false)]);
        assert_eq!(parse("***x***"), vec![r("x", true, true, false)]);
        assert_eq!(parse("__**x**__"), vec![r("x", true, false, true)]);
    }

    #[test]
    fn sem_par_ou_com_espaco_fica_literal() {
        for t in ["2 * 3 * 4", "a ** b", "**aberto", "snake_case_nome", "a__b__c", "5*3*2", "** x**", "x **y **"] {
            assert!(!has_format(t), "{t}");
            assert_eq!(strip(t), t);
        }
    }

    #[test]
    fn link_nao_quebra() {
        assert_eq!(strip("veja https://a.com/x_y__z*w ok"), "veja https://a.com/x_y__z*w ok");
        assert_eq!(parse("**https://a.com/x**"), vec![r("https://a.com/x", true, false, false)]);
    }

    #[test]
    fn mencao_e_emoji() {
        assert_eq!(parse("**oi @Caduu 😀**"), vec![r("oi @Caduu 😀", true, false, false)]);
    }

    #[test]
    fn markdown() {
        assert_eq!(to_markdown(&parse("a **b c** d.")), "a **b c** d\\.");
        assert_eq!(to_markdown(&parse("__u__")), "<u>u</u>");
        assert_eq!(to_markdown(&parse("x\ny")), "x\\\ny");
    }

    #[test]
    fn alternar() {
        // seleciona "mundo" em "oi mundo"
        assert_eq!(toggle("oi mundo", 3, 8, Kind::Bold), ("oi **mundo**".to_string(), 5, 10));
        // de novo: tira
        assert_eq!(toggle("oi **mundo**", 5, 10, Kind::Bold), ("oi mundo".to_string(), 3, 8));
        // sem seleção
        assert_eq!(toggle("oi ", 3, 3, Kind::Italic), ("oi **".to_string(), 4, 4));
        assert_eq!(toggle("oi ", 3, 3, Kind::Underline), ("oi ____".to_string(), 5, 5));
        // seleção com os símbolos incluídos
        assert_eq!(toggle("**a**", 0, 5, Kind::Bold), ("a".to_string(), 0, 1));
        // espaço na ponta fica de fora
        assert_eq!(toggle("a b c", 1, 4, Kind::Bold), ("a **b** c".to_string(), 4, 5));
        // seleção com negrito no meio: tira o que já tinha
        assert_eq!(toggle("a **b** c", 0, 9, Kind::Bold), ("a b c".to_string(), 0, 5));
    }
}
