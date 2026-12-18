//! Texto das mensagens: **negrito**, *itálico*, __sublinhado__, links e @menções (mesma sintaxe do app do PC).
use leptos::prelude::*;

#[derive(Clone, Default, PartialEq)]
pub struct Run {
    pub text: String,
    pub b: bool,
    pub i: bool,
    pub u: bool,
    pub link: bool,
    pub mention: bool,
}

fn is_name(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '-'
}

/// Acha o fechamento `mark` depois de `from` (sem espaço colado antes dele).
fn find_close(s: &[char], from: usize, mark: &[char]) -> Option<usize> {
    let mut k = from;
    while k + mark.len() <= s.len() {
        if s[k..k + mark.len()] == *mark && k > from && !s[k - 1].is_whitespace() {
            return Some(k);
        }
        k += 1;
    }
    None
}

fn markup(s: &[char], b: bool, i: bool, u: bool, out: &mut Vec<Run>) {
    let mut plain = String::new();
    let flush = |plain: &mut String, out: &mut Vec<Run>| {
        if !plain.is_empty() {
            mentions(&std::mem::take(plain), b, i, u, out);
        }
    };
    let mut k = 0;
    while k < s.len() {
        let two = |m: char| k + 1 < s.len() && s[k] == m && s[k + 1] == m;
        let opener_ok = |len: usize| s.get(k + len).is_some_and(|c| !c.is_whitespace());
        let word_before = k > 0 && is_name(s[k - 1]);
        if (two('*') || two('_')) && opener_ok(2) && !(s[k] == '_' && word_before) {
            let mark = [s[k], s[k]];
            if let Some(e) = find_close(s, k + 2, &mark) {
                flush(&mut plain, out);
                if s[k] == '*' { markup(&s[k + 2..e], true, i, u, out) } else { markup(&s[k + 2..e], b, i, true, out) }
                k = e + 2;
                continue;
            }
        }
        if s[k] == '*' && opener_ok(1) && !two('*') {
            if let Some(e) = find_close(s, k + 1, &['*']) {
                flush(&mut plain, out);
                markup(&s[k + 1..e], b, true, u, out);
                k = e + 1;
                continue;
            }
        }
        plain.push(s[k]);
        k += 1;
    }
    flush(&mut plain, out);
}

fn mentions(t: &str, b: bool, i: bool, u: bool, out: &mut Vec<Run>) {
    let chars: Vec<char> = t.chars().collect();
    let mut cur = String::new();
    let mut k = 0;
    while k < chars.len() {
        if chars[k] == '@' && (k == 0 || !is_name(chars[k - 1])) && chars.get(k + 1).is_some_and(|c| is_name(*c)) {
            if !cur.is_empty() {
                out.push(Run { text: std::mem::take(&mut cur), b, i, u, ..Default::default() });
            }
            let mut e = k + 1;
            while e < chars.len() && is_name(chars[e]) {
                e += 1;
            }
            out.push(Run { text: chars[k..e].iter().collect(), b, i, u, mention: true, ..Default::default() });
            k = e;
        } else {
            cur.push(chars[k]);
            k += 1;
        }
    }
    if !cur.is_empty() {
        out.push(Run { text: cur, b, i, u, ..Default::default() });
    }
}

pub fn parse(text: &str) -> Vec<Run> {
    let mut out = vec![];
    let mut rest = text;
    loop {
        let at = ["https://", "http://"].iter().filter_map(|p| rest.find(p)).min();
        let Some(at) = at else { break };
        let (before, tail) = rest.split_at(at);
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        let url = tail[..end].trim_end_matches(['.', ',', ')', '!', '?', '*', '_']);
        if url.len() <= 8 {
            markup(&rest.chars().collect::<Vec<_>>(), false, false, false, &mut out);
            return out;
        }
        markup(&before.chars().collect::<Vec<_>>(), false, false, false, &mut out);
        out.push(Run { text: url.to_string(), link: true, ..Default::default() });
        rest = &tail[url.len()..];
    }
    markup(&rest.chars().collect::<Vec<_>>(), false, false, false, &mut out);
    out
}

/// `me` = o meu @usuario (e @everyone) para destacar quando me citam.
pub fn view(text: &str, me: &str) -> impl IntoView {
    let me = format!("@{}", me.to_lowercase());
    parse(text)
        .into_iter()
        .map(|r| {
            let mut style = String::new();
            if r.b { style.push_str("font-weight:700;"); }
            if r.i { style.push_str("font-style:italic;"); }
            if r.u { style.push_str("text-decoration:underline;"); }
            if r.link {
                let href = r.text.clone();
                view! { <a href=href target="_blank" rel="noopener noreferrer" style=style class="lnk">{r.text}</a> }.into_any()
            } else if r.mention {
                let lower = r.text.to_lowercase();
                let hit = lower == me || lower == "@everyone";
                view! { <span class="mn" class:hit=hit style=style>{r.text}</span> }.into_any()
            } else {
                view! { <span style=style>{r.text}</span> }.into_any()
            }
        })
        .collect_view()
}
