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

/// Um símbolo de abrir ainda sem par.
struct Open {
    style: u8,
    at: usize,
    len: usize,
    /// os dois símbolos de um `***`: a ordem entre eles só se sabe quando um fecha
    triple: Option<usize>,
}

const B: u8 = 1;
const I: u8 = 2;
const U: u8 = 4;

/// Um par encontrado: onde estão o símbolo que abre e o que fecha.
struct Pair {
    style: u8,
    open: (usize, usize),
    close: (usize, usize),
}

/// Casa os símbolos que abrem com os que fecham (o último aberto fecha primeiro). O que fica sem
/// par continua como texto comum.
fn pairs(s: &str) -> Vec<Pair> {
    let mut found = Vec::new();
    let mut stack: Vec<Open> = Vec::new();
    let mut pos = 0;
    while pos < s.len() {
        let rest = &s[pos..];
        if let Some(n) = url_at(rest) {
            pos += n;
            continue;
        }
        let c = rest.chars().next().unwrap();
        let run = match c {
            '*' => rest.len() - rest.trim_start_matches('*').len(),
            // só o par de sublinhados é símbolo; um sozinho ou três são texto
            '_' => rest.len() - rest.trim_start_matches('_').len(),
            _ => {
                pos += c.len_utf8();
                continue;
            }
        };
        if c == '_' && run != 2 {
            pos += run;
            continue;
        }
        let prev = s[..pos].chars().next_back();
        let next = s[pos + run..].chars().next();
        // letra, número ou um `_` sozinho contam como "palavra"; o par `__` é símbolo
        let (before, after) = (&s[..pos], &s[pos + run..]);
        let word_before = prev.is_some_and(is_word) && !before.ends_with("__");
        let word_next = next.is_some_and(is_word) && !after.starts_with("__");
        let mut used = 0;
        // 1) fecha o que der
        if prev.is_some_and(|p| !p.is_whitespace()) {
            while used < run {
                let left = run - used;
                // sozinho, `*` e `__` não fecham no meio de uma palavra
                let word_after = left == run && word_next;
                let fits = |o: &Open| match (c, o.style) {
                    ('_', U) => !word_after,
                    ('*', B) => left >= 2,
                    ('*', I) => left == 1 || left >= 3 || o.triple.is_some(),
                    _ => false,
                };
                let Some(mut k) = (0..stack.len()).rev().find(|&k| fits(&stack[k]) && stack[k].at + stack[k].len < pos + used) else {
                    break;
                };
                // `***x** y*`: o negrito do `***` fecha antes e o itálico fica por fora
                if let Some(group) = stack[k].triple {
                    if left == 2 {
                        if let Some(b) = (0..stack.len()).find(|&j| stack[j].triple == Some(group) && stack[j].style == B) {
                            k = b;
                        }
                    }
                }
                if c == '*' && stack[k].style == I && (left == 2 || (left == 1 && word_after)) {
                    break;
                }
                let o = stack.remove(k);
                // o que foi aberto depois e não fechou fica como texto
                let keep_partner = o.triple;
                let mut j = k;
                while j < stack.len() {
                    if keep_partner.is_some() && stack[j].triple == keep_partner {
                        j += 1;
                    } else {
                        stack.remove(j);
                    }
                }
                let len = if o.style == I { 1 } else { 2 };
                // num `***` o símbolo de dentro é o que fecha primeiro
                let mut open_at = o.at;
                if let Some(group) = o.triple {
                    if let Some(p) = stack.iter_mut().find(|p| p.triple == Some(group)) {
                        // quem sobra fica do lado de fora
                        p.at = group;
                        p.triple = None;
                        open_at = group + p.len;
                    }
                }
                found.push(Pair { style: o.style, open: (open_at, len), close: (pos + used, len) });
                used += len;
            }
        }
        // 2) o que sobrou pode abrir
        let left = run - used;
        if left > 0 && left <= 3 && next.is_some_and(|n| !n.is_whitespace()) {
            // `*` e `__` não valem no meio de uma palavra (snake_case, 2*3*4, __init__)
            let inside_word = used == 0 && word_before;
            let at = pos + used;
            match (c, left) {
                ('_', _) if !inside_word => stack.push(Open { style: U, at, len: 2, triple: None }),
                ('*', 1) if !inside_word => stack.push(Open { style: I, at, len: 1, triple: None }),
                ('*', 2) => stack.push(Open { style: B, at, len: 2, triple: None }),
                ('*', 3) => {
                    stack.push(Open { style: B, at, len: 2, triple: Some(at) });
                    stack.push(Open { style: I, at: at + 2, len: 1, triple: Some(at) });
                }
                _ => {}
            }
        }
        pos += run;
    }
    found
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

/// Separa o texto em pedaços com a formatação de cada um (sem os símbolos).
pub fn parse(text: &str) -> Vec<Run> {
    let found = pairs(text);
    // 1 = este byte é um símbolo (some da tela); o resto soma os estilos dos pares em volta
    let mut hidden = vec![false; text.len()];
    let mut style = vec![0u8; text.len()];
    for p in &found {
        for (at, len) in [p.open, p.close] {
            hidden[at..at + len].iter_mut().for_each(|h| *h = true);
        }
        style[p.open.0 + p.open.1..p.close.0].iter_mut().for_each(|s| *s |= p.style);
    }
    let mut out = Vec::new();
    for (i, c) in text.char_indices() {
        if !hidden[i] {
            let s = style[i];
            let mut buf = [0; 4];
            push(&mut out, c.encode_utf8(&mut buf), s & B != 0, s & I != 0, s & U != 0);
        }
    }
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

}
