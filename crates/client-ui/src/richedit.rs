//! Caixa de texto que mostra o RESULTADO da formatação enquanto a pessoa escreve (sem `**`, `*` ou `__`).
//!
//! O `TextInput` do Slint não aceita estilos por trecho. Por isso ele guarda só o texto limpo (e cuida
//! do teclado, dos acentos, da seleção e da área de transferência), e aqui fica, em paralelo, a
//! formatação de cada letra. Quando há algo formatado, a tela desenha as letras por cima dele, com
//! cursor e seleção próprios. O texto que sai da caixa continua na escrita de sempre (`**negrito**`,
//! `*itálico*`, `__sublinhado__`), a mesma que o servidor guarda e as mensagens antigas usam.
use std::{cell::RefCell, collections::HashMap};

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::richtext::{self, Kind};

pub const BOLD: u8 = 1;
pub const ITALIC: u8 = 2;
pub const UNDERLINE: u8 = 4;

fn bit(kind: Kind) -> u8 {
    match kind {
        Kind::Bold => BOLD,
        Kind::Italic => ITALIC,
        Kind::Underline => UNDERLINE,
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

// ---------------------------------------------------------------- texto <-> formatação

/// Texto guardado (com os símbolos) -> letras limpas e a formatação de cada uma.
pub fn load(md: &str) -> (Vec<char>, Vec<u8>) {
    let (mut text, mut mask) = (Vec::new(), Vec::new());
    for r in richtext::parse(md) {
        let m = (r.bold as u8 * BOLD) | (r.italic as u8 * ITALIC) | (r.underline as u8 * UNDERLINE);
        for c in r.text.chars() {
            text.push(c);
            mask.push(m);
        }
    }
    (text, mask)
}

/// Letras e formatação -> texto guardado. Sem formatação, sai exatamente o que foi digitado.
pub fn serialize(text: &[char], mask: &[u8]) -> String {
    let mut out = String::new();
    write_range(text, mask, 0, text.len(), BOLD | ITALIC | UNDERLINE, &mut out);
    out
}

fn write_range(text: &[char], mask: &[u8], from: usize, to: usize, allowed: u8, out: &mut String) {
    let mut i = from;
    while i < to {
        let here = mask[i] & allowed;
        // símbolo colado em espaço não funciona: o espaço fica de fora
        if here == 0 || text[i].is_whitespace() {
            out.push(text[i]);
            i += 1;
            continue;
        }
        // abre primeiro o estilo que vai mais longe, para os outros ficarem por dentro dele
        let (mut style, mut end) = (0u8, i);
        for s in [UNDERLINE, BOLD, ITALIC] {
            if here & s == 0 {
                continue;
            }
            let e = (i..to).find(|&j| mask[j] & s == 0).unwrap_or(to);
            if e > end {
                (style, end) = (s, e);
            }
        }
        while text[end - 1].is_whitespace() {
            end -= 1;
        }
        let marker = match style {
            BOLD => "**",
            ITALIC => "*",
            _ => "__",
        };
        out.push_str(marker);
        write_range(text, mask, i, end, allowed & !style, out);
        out.push_str(marker);
        i = end;
    }
}

// ---------------------------------------------------------------- edição

/// A escrita guardada só aceita itálico e sublinhado em palavras inteiras (é o que protege `snake_case`
/// e `2*3*4`). Então, se parte de uma palavra tem um deles, a palavra inteira passa a ter: o que
/// aparece na caixa é exatamente o que vai ser enviado.
fn whole_words(text: &[char], mask: &mut [u8]) {
    let mut i = 0;
    while i < text.len() {
        if !is_word(text[i]) {
            i += 1;
            continue;
        }
        let end = (i..text.len()).find(|&j| !is_word(text[j])).unwrap_or(text.len());
        let any = mask[i..end].iter().fold(0, |a, m| a | m) & (ITALIC | UNDERLINE);
        mask[i..end].iter_mut().for_each(|m| *m |= any);
        i = end;
    }
}

/// O texto mudou (digitou, colou, apagou). `cursor` é a posição do cursor depois da mudança, em letras.
/// O que foi inserido ganha o estilo `typing`.
pub fn apply_edit(old: &[char], mask: &[u8], new: &[char], cursor: usize, typing: u8) -> Vec<u8> {
    let cursor = cursor.min(new.len());
    // o que vem depois do cursor é o fim que não mudou: assim "aa|" + "a" insere no lugar certo
    let max_tail = (new.len() - cursor).min(old.len());
    let tail = (0..max_tail).take_while(|&k| old[old.len() - 1 - k] == new[new.len() - 1 - k]).count();
    let max_head = old.len().min(new.len()) - tail;
    let head = (0..max_head).take_while(|&k| old[k] == new[k]).count();
    let mut out = Vec::with_capacity(new.len());
    out.extend_from_slice(&mask[..head]);
    out.extend(std::iter::repeat_n(typing, new.len() - head - tail));
    out.extend_from_slice(&mask[old.len() - tail..]);
    // só quando entrou coisa nova: apagar não espalha estilo
    if new.len() > head + tail && out.iter().any(|m| *m != 0) {
        whole_words(new, &mut out);
    }
    out
}

/// Botão B / I / U com texto selecionado: se a seleção toda já tem o estilo, tira; senão, põe.
pub fn toggle_selection(text: &[char], mask: &mut [u8], lo: usize, hi: usize, style: u8) {
    let (mut lo, mut hi) = (lo.min(text.len()), hi.min(text.len()));
    if style != BOLD {
        // itálico e sublinhado valem para a palavra inteira
        while lo > 0 && lo < hi && is_word(text[lo]) && is_word(text[lo - 1]) {
            lo -= 1;
        }
        while hi < text.len() && hi > lo && is_word(text[hi - 1]) && is_word(text[hi]) {
            hi += 1;
        }
    }
    let on = !selection_has(text, mask, lo, hi, style);
    for m in &mut mask[lo..hi] {
        *m = if on { *m | style } else { *m & !style };
    }
}

fn selection_has(text: &[char], mask: &[u8], lo: usize, hi: usize, style: u8) -> bool {
    let mut letters = (lo..hi).filter(|&i| !text[i].is_whitespace()).peekable();
    letters.peek().is_some() && letters.all(|i| mask[i] & style != 0)
}

impl Editor {
    /// Texto trocado por fora da caixa (editar mensagem, emoji, limpar depois de enviar).
    fn replace(&mut self, md: &str) {
        let (text, mask) = load(md);
        self.cursor = text.len();
        // caixa vazia: fica só o que foi ligado no botão, nunca o estilo do texto que estava lá
        self.typing = if text.is_empty() { self.clicked } else { style_before(&mask, text.len()) };
        (self.text, self.mask, self.scroll) = (text, mask, 0.0);
    }

    /// O cursor foi para `cursor` sem ser por digitação: o estilo passa a ser o do lugar.
    fn moved(&mut self, cursor: usize) {
        if cursor != self.cursor {
            self.typing = style_before(&self.mask, cursor);
            (self.cursor, self.clicked) = (cursor, 0);
        }
    }

    /// Botão B / I / U sem nada selecionado: liga ou desliga para o que for digitado daqui em diante.
    fn switch(&mut self, cursor: usize, style: u8) {
        self.moved(cursor);
        self.typing ^= style;
        self.clicked = self.typing;
    }
}

/// Estilo com que a próxima letra sai quando o cursor está em `cursor` (o da letra anterior).
pub fn style_before(mask: &[u8], cursor: usize) -> u8 {
    cursor.checked_sub(1).and_then(|i| mask.get(i)).copied().unwrap_or(0)
}

// ---------------------------------------------------------------- posições na tela

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pos {
    pub x: f32,
    pub line: usize,
    pub w: f32,
}

/// Onde cada letra é desenhada e onde fica o cursor depois da última (`end`).
pub struct Layout {
    pub pos: Vec<Pos>,
    pub end: Pos,
}

impl Layout {
    /// Quebra as linhas por palavra (palavra maior que a linha quebra por letra), como a caixa normal.
    pub fn new(text: &[char], widths: &[f32], max: f32, multiline: bool) -> Layout {
        let mut pos = Vec::with_capacity(text.len());
        let (mut x, mut line) = (0.0f32, 0usize);
        for i in 0..text.len() {
            let c = text[i];
            if multiline && c != '\n' && !c.is_whitespace() && x > 0.0 {
                let starts_word = i == 0 || text[i - 1].is_whitespace();
                let word: f32 = if starts_word {
                    (i..text.len()).take_while(|&j| !text[j].is_whitespace()).map(|j| widths[j]).sum()
                } else {
                    0.0
                };
                if (starts_word && x + word > max && word <= max) || x + widths[i] > max {
                    (x, line) = (0.0, line + 1);
                }
            }
            let w = if c == '\n' { 0.0 } else { widths[i] };
            pos.push(Pos { x, line, w });
            x += w;
            if multiline && c == '\n' {
                (x, line) = (0.0, line + 1);
            }
        }
        Layout { end: Pos { x, line, w: 0.0 }, pos }
    }

    pub fn caret(&self, i: usize) -> Pos {
        self.pos.get(i).copied().unwrap_or(self.end)
    }

    /// Posição do cursor (em letras) mais perto do ponto clicado.
    pub fn hit(&self, x: f32, line: usize) -> usize {
        let line = line.min(self.end.line);
        let mut best: Option<(f32, usize)> = None;
        for i in 0..=self.pos.len() {
            let p = self.caret(i);
            if p.line != line {
                continue;
            }
            let d = (p.x - x).abs();
            if best.is_none_or(|(b, _)| d < b) {
                best = Some((d, i));
            }
        }
        best.map_or(self.pos.len(), |(_, i)| i)
    }
}

/// A palavra em volta de `i` (duplo clique).
pub fn word_at(text: &[char], i: usize) -> (usize, usize) {
    let mut lo = i.min(text.len());
    if (lo == text.len() || !is_word(text[lo])) && lo > 0 && is_word(text[lo - 1]) {
        lo -= 1;
    }
    if lo >= text.len() || !is_word(text[lo]) {
        return (i.min(text.len()), i.min(text.len()));
    }
    let mut hi = lo;
    while lo > 0 && is_word(text[lo - 1]) {
        lo -= 1;
    }
    while hi < text.len() && is_word(text[hi]) {
        hi += 1;
    }
    (lo, hi)
}

fn to_chars(s: &str, byte: i32) -> usize {
    let byte = (byte.max(0) as usize).min(s.len());
    s.char_indices().take_while(|(i, _)| *i < byte).count()
}

fn to_bytes(text: &[char], i: usize) -> i32 {
    text.iter().take(i).map(|c| c.len_utf8()).sum::<usize>() as i32
}

// ---------------------------------------------------------------- ligação com a tela

#[derive(Default)]
struct Editor {
    text: Vec<char>,
    mask: Vec<u8>,
    /// estilo com que a próxima letra vai sair (é o que os botões B I U mostram marcado)
    typing: u8,
    /// o que a pessoa ligou no botão: continua ligado com a caixa vazia (ex.: depois de enviar),
    /// até ela desligar ou levar o cursor para outro lugar
    clicked: u8,
    /// última posição do cursor já tratada; se mudou sem digitar, o estilo segue a letra anterior
    cursor: usize,
    scroll: f32,
    line_h: f32,
    top: f32,
    layout: Option<Layout>,
}

#[derive(Default)]
struct State {
    editors: HashMap<i32, Editor>,
    next: i32,
    /// largura de cada letra, medida pela própria tela (letra, negrito, itálico, tamanho)
    widths: HashMap<String, f32>,
    tick_pending: bool,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

fn with<R>(id: i32, f: impl FnOnce(&mut Editor) -> R) -> R {
    STATE.with(|s| f(s.borrow_mut().editors.entry(id).or_default()))
}

/// Trocou a fonte: mede as letras de novo.
pub fn forget_widths() {
    STATE.with(|s| s.borrow_mut().widths.clear());
}

pub fn wire(window: &crate::MainWindow) {
    let fmt = window.global::<crate::Fmt>();
    fmt.on_new_editor(|| {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            s.next += 1;
            s.next
        })
    });
    // texto vindo de fora (editar mensagem, emoji, limpar depois de enviar): devolve o texto limpo
    fmt.on_load(|id, md| {
        with(id, |e| {
            e.replace(&md);
            e.text.iter().collect::<String>().into()
        })
    });
    // a pessoa mexeu no texto: devolve o texto como vai ser guardado
    fmt.on_edited(|id, plain, cursor| {
        with(id, |e| {
            let new: Vec<char> = plain.chars().collect();
            let at = to_chars(&plain, cursor);
            e.mask = apply_edit(&e.text, &e.mask, &new, at, e.typing);
            (e.text, e.cursor) = (new, at);
            serialize(&e.text, &e.mask).into()
        })
    });
    fmt.on_press(|id, kind, anchor, cursor| {
        with(id, |e| {
            if let Some(style) = Kind::from_index(kind).map(bit) {
                let plain: String = e.text.iter().collect();
                let (a, c) = (to_chars(&plain, anchor), to_chars(&plain, cursor));
                if a == c {
                    e.switch(c, style);
                } else {
                    toggle_selection(&e.text, &mut e.mask, a.min(c), a.max(c), style);
                    e.typing = style_before(&e.mask, a.max(c));
                }
                e.cursor = c;
            }
            serialize(&e.text, &e.mask).into()
        })
    });
    fmt.on_view(|id, anchor, cursor, width, height, multiline, size, _tick| view(id, anchor, cursor, width, height, multiline, size));
    fmt.on_hit(|id, x, y| {
        with(id, |e| {
            let Some(l) = &e.layout else { return 0 };
            let line = ((y - e.top) / e.line_h.max(1.0)).max(0.0) as usize;
            to_bytes(&e.text, l.hit(x + e.scroll, line))
        })
    });
    fmt.on_vertical(|id, cursor, dir| {
        with(id, |e| {
            let plain: String = e.text.iter().collect();
            let at = to_chars(&plain, cursor);
            let Some(l) = &e.layout else { return cursor };
            let p = l.caret(at);
            let line = p.line as i32 + dir;
            if line < 0 {
                return 0;
            }
            if line as usize > l.end.line {
                return plain.len() as i32;
            }
            to_bytes(&e.text, l.hit(p.x, line as usize))
        })
    });
    fmt.on_word_start(|id, at| with(id, |e| word_bytes(e, at).0));
    fmt.on_word_end(|id, at| with(id, |e| word_bytes(e, at).1));
    let weak = window.as_weak();
    fmt.on_measured(move |key, width| {
        let schedule = STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.widths.insert(key.to_string(), width).is_some() {
                return false;
            }
            !std::mem::replace(&mut s.tick_pending, true)
        });
        if schedule {
            // chamado enquanto a tela está sendo montada: o redesenho fica para logo depois
            let weak = weak.clone();
            slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                STATE.with(|s| s.borrow_mut().tick_pending = false);
                if let Some(w) = weak.upgrade() {
                    let fmt = w.global::<crate::Fmt>();
                    fmt.set_tick(fmt.get_tick() + 1);
                }
            });
        }
    });
}

fn word_bytes(e: &Editor, at: i32) -> (i32, i32) {
    let plain: String = e.text.iter().collect();
    let (lo, hi) = word_at(&e.text, to_chars(&plain, at));
    (to_bytes(&e.text, lo), to_bytes(&e.text, hi))
}

#[allow(clippy::too_many_arguments)]
fn view(id: i32, anchor: i32, cursor: i32, width: f32, height: f32, multiline: bool, size: f32) -> crate::FmtView {
    STATE.with(|s| {
        let s = &mut *s.borrow_mut();
        let e = s.editors.entry(id).or_default();
        let plain: String = e.text.iter().collect();
        let (a, c) = (to_chars(&plain, anchor), to_chars(&plain, cursor));
        // o cursor andou sem ser por digitação (clique, setas): o estilo passa a ser o do lugar
        if a == c {
            e.moved(c);
        }
        let shown = |style: u8| {
            if a == c { e.typing & style != 0 } else { selection_has(&e.text, &e.mask, a.min(c), a.max(c), style) }
        };
        let mut v = crate::FmtView {
            on_bold: shown(BOLD),
            on_italic: shown(ITALIC),
            on_underline: shown(UNDERLINE),
            ..Default::default()
        };
        v.active = e.mask.iter().any(|m| *m != 0);
        if !v.active {
            e.layout = None;
            return v;
        }
        let mut need: Vec<crate::FmtNeed> = Vec::new();
        let mut asked = std::collections::HashSet::new();
        let widths: Vec<f32> = e
            .text
            .iter()
            .zip(&e.mask)
            .map(|(&ch, &m)| {
                if ch == '\n' {
                    return 0.0;
                }
                let (bold, italic) = (m & BOLD != 0, m & ITALIC != 0);
                let key = format!("{}.{}.{}.{}", ch as u32, bold as u8, italic as u8, (size * 10.0) as i32);
                match s.widths.get(&key) {
                    Some(w) => *w,
                    None => {
                        if asked.insert(key.clone()) {
                            need.push(crate::FmtNeed { key: key.into(), ch: ch.to_string().into(), bold, italic });
                        }
                        size * 0.55
                    }
                }
            })
            .collect();
        let l = Layout::new(&e.text, &widths, (width - 2.0).max(1.0), multiline);
        let line_h = (size * 1.36).round();
        let caret = l.caret(c);
        if multiline {
            (e.scroll, e.top) = (0.0, 0.0);
        } else {
            // uma linha só: rola para o lado o necessário para o cursor aparecer
            let total = l.end.x + 2.0;
            if caret.x - e.scroll > width - 2.0 {
                e.scroll = caret.x - width + 2.0;
            }
            if caret.x < e.scroll {
                e.scroll = caret.x;
            }
            e.scroll = e.scroll.min((total - width).max(0.0)).max(0.0);
            e.top = ((height - line_h) / 2.0).max(0.0);
        }
        e.line_h = line_h;
        let (lo, hi) = (a.min(c), a.max(c));
        let glyphs: Vec<crate::FmtGlyph> = e
            .text
            .iter()
            .enumerate()
            .map(|(i, ch)| {
                let p = l.pos[i];
                let m = e.mask[i];
                let selected = i >= lo && i < hi;
                crate::FmtGlyph {
                    ch: if *ch == '\n' { Default::default() } else { ch.to_string().into() },
                    x: p.x - e.scroll,
                    y: e.top + p.line as f32 * line_h,
                    // quebra de linha selecionada ainda aparece marcada
                    w: if *ch == '\n' && selected { size * 0.4 } else { p.w },
                    bold: m & BOLD != 0,
                    italic: m & ITALIC != 0,
                    underline: m & UNDERLINE != 0,
                    selected,
                }
            })
            .collect();
        v.glyphs = ModelRc::new(VecModel::from(glyphs));
        v.need = ModelRc::new(VecModel::from(need));
        v.caret_x = caret.x - e.scroll;
        v.caret_y = e.top + caret.line as f32 * line_h;
        v.line_h = line_h;
        v.height = (l.end.line + 1) as f32 * line_h;
        v.has_selection = a != c;
        e.layout = Some(l);
        v
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chars(s: &str) -> Vec<char> {
        s.chars().collect()
    }

    /// Digita `s` no fim, letra por letra, com o estilo dado.
    fn type_in(text: &mut Vec<char>, mask: &mut Vec<u8>, s: &str, style: u8) {
        for c in s.chars() {
            let mut new = text.clone();
            new.push(c);
            *mask = apply_edit(text, mask, &new, new.len(), style);
            *text = new;
        }
    }

    /// Guardar e abrir de novo tem de dar a mesma formatação em todas as letras (espaços não contam).
    fn round_trip(text: &[char], mask: &[u8]) -> Result<(), String> {
        let md = serialize(text, mask);
        let (t2, m2) = load(&md);
        if t2 != text {
            return Err(format!("texto mudou: {md:?} -> {:?}", t2.iter().collect::<String>()));
        }
        for i in 0..text.len() {
            if !text[i].is_whitespace() && mask[i] != m2[i] {
                return Err(format!("estilo mudou na letra {i} de {md:?}: {} -> {}", mask[i], m2[i]));
            }
        }
        Ok(())
    }

    #[test]
    fn sem_formatacao_sai_como_digitado() {
        for s in ["oi", "2 * 3 * 4", "snake_case", "a ** b", ""] {
            assert_eq!(serialize(&chars(s), &vec![0; s.len()]), s);
        }
    }

    #[test]
    fn todas_as_combinacoes_em_tres_palavras_voltam_iguais() {
        let text = chars("aa bb cc");
        let mut falhas = Vec::new();
        for a in 0..8u8 {
            for b in 0..8u8 {
                for c in 0..8u8 {
                    // o espaço entre duas palavras com o mesmo estilo pode ou não estar marcado
                    for join in [false, true] {
                        let sp = |x: u8, y: u8| if join { x & y } else { 0 };
                        let mask = [a, a, sp(a, b), b, b, sp(b, c), c, c];
                        if let Err(e) = round_trip(&text, &mask) {
                            falhas.push(e);
                        }
                    }
                }
            }
        }
        assert!(falhas.is_empty(), "{} falhas, ex.: {:?}", falhas.len(), &falhas[..falhas.len().min(8)]);
    }

    #[test]
    fn pontuacao_acentos_e_linhas_voltam_iguais() {
        for style in 1..8u8 {
            for s in ["olá, você!", "(teste)", "linha um\nlinha dois", "@Caduu 😀 ok"] {
                let t = chars(s);
                let m = vec![style; t.len()];
                round_trip(&t, &m).unwrap();
            }
        }
    }

    #[test]
    fn misturas_ao_acaso_numa_frase_voltam_iguais() {
        // cada palavra com um estilo sorteado (gerador fixo, para o teste ser sempre igual)
        let text = chars("um dois tres quatro cinco seis sete oito nove");
        let mut seed = 12345u64;
        for _ in 0..3000 {
            let mut mask = vec![0u8; text.len()];
            let mut style = 0u8;
            for i in 0..text.len() {
                if i == 0 || text[i - 1] == ' ' {
                    seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
                    style = (seed >> 33) as u8 % 8;
                }
                mask[i] = style;
                if text[i] == ' ' {
                    mask[i] = if (seed >> 40) & 1 == 1 { style } else { 0 };
                }
            }
            // o espaço só pode estar marcado com o que as duas palavras vizinhas têm
            for i in 1..text.len() - 1 {
                if text[i] == ' ' {
                    mask[i] &= mask[i - 1] & mask[i + 1];
                }
            }
            round_trip(&text, &mask).unwrap();
        }
    }

    #[test]
    fn ligar_digitar_desligar() {
        let (mut t, mut m) = (Vec::new(), Vec::new());
        type_in(&mut t, &mut m, "um ", 0);
        type_in(&mut t, &mut m, "dois ", BOLD);
        type_in(&mut t, &mut m, "tres", 0);
        assert_eq!(serialize(&t, &m), "um **dois** tres");
    }

    #[test]
    fn selecionar_uma_palavra_marca_so_ela_e_de_novo_tira() {
        for (style, md) in [(BOLD, "um **dois** tres"), (ITALIC, "um *dois* tres"), (UNDERLINE, "um __dois__ tres")] {
            let t = chars("um dois tres");
            let mut m = vec![0; t.len()];
            toggle_selection(&t, &mut m, 3, 7, style);
            assert_eq!(serialize(&t, &m), md);
            toggle_selection(&t, &mut m, 3, 7, style);
            assert_eq!(serialize(&t, &m), "um dois tres");
        }
    }

    #[test]
    fn combinar_os_tres() {
        let t = chars("um dois tres");
        let mut m = vec![0; t.len()];
        for s in [BOLD, ITALIC, UNDERLINE] {
            toggle_selection(&t, &mut m, 3, 7, s);
        }
        round_trip(&t, &m).unwrap();
        toggle_selection(&t, &mut m, 3, 7, BOLD);
        assert_eq!(m[3], ITALIC | UNDERLINE);
        round_trip(&t, &m).unwrap();
    }

    #[test]
    fn italico_em_pedaco_vale_para_a_palavra_e_negrito_pode_ser_pedaco() {
        let t = chars("palavra");
        let mut m = vec![0; t.len()];
        toggle_selection(&t, &mut m, 2, 4, ITALIC);
        assert_eq!(serialize(&t, &m), "*palavra*");
        let mut m = vec![0; t.len()];
        toggle_selection(&t, &mut m, 2, 4, BOLD);
        assert_eq!(serialize(&t, &m), "pa**la**vra");
        round_trip(&t, &m).unwrap();
    }

    #[test]
    fn apagar_e_inserir_no_meio_mantem_o_resto() {
        let (t, m) = load("um **dois** tres");
        // apaga "um "
        let new = chars("dois tres");
        let m2 = apply_edit(&t, &m, &new, 0, 0);
        assert_eq!(serialize(&new, &m2), "**dois** tres");
        // insere letra igual à vizinha: o cursor diz onde entrou
        let (t, m) = load("**aa** a");
        let new = chars("aaa a");
        assert_eq!(apply_edit(&t, &m, &new, 3, 0), vec![BOLD, BOLD, 0, 0, 0]);
    }

    #[test]
    fn caixa_vazia_so_guarda_o_que_foi_ligado_no_botao() {
        let mut e = Editor::default();
        // editar uma mensagem em negrito, andar dentro dela e cancelar: nada fica ligado
        e.replace("**negrito**");
        e.moved(3);
        assert_eq!(e.typing, BOLD);
        e.replace("");
        assert_eq!(e.typing, 0);
        // ligou no botão e enviou: continua ligado na caixa vazia
        e.switch(0, ITALIC);
        e.replace("");
        assert_eq!(e.typing, ITALIC);
        // desligou: fica desligado
        e.switch(0, ITALIC);
        e.replace("");
        assert_eq!(e.typing, 0);
    }

    #[test]
    fn abrir_mensagem_antiga() {
        let (t, m) = load("**oi** *tudo* __bem__");
        assert_eq!(t.iter().collect::<String>(), "oi tudo bem");
        assert_eq!(serialize(&t, &m), "**oi** *tudo* __bem__");
    }

    #[test]
    fn linhas_cursor_e_clique() {
        let t = chars("aaa bbb");
        let w = vec![10.0; t.len()];
        let l = Layout::new(&t, &w, 45.0, true);
        assert_eq!((l.caret(4).line, l.caret(4).x), (1, 0.0));
        assert_eq!((l.end.line, l.end.x), (1, 30.0));
        assert_eq!(l.hit(11.0, 0), 1);
        assert_eq!(l.hit(500.0, 1), 7);
        let one = Layout::new(&t, &w, 45.0, false);
        assert_eq!((one.end.line, one.end.x), (0, 70.0));
        let nl = Layout::new(&chars("a\nb"), &[10.0, 0.0, 10.0], 100.0, true);
        assert_eq!((nl.caret(2).line, nl.caret(1).line), (1, 0));
    }

    #[test]
    fn duplo_clique_pega_a_palavra() {
        let t = chars("oi mundo!");
        assert_eq!(word_at(&t, 5), (3, 8));
        assert_eq!(word_at(&t, 8), (3, 8));
        assert_eq!(word_at(&chars("a  b"), 2), (2, 2));
    }

    #[test]
    fn posicoes_em_bytes_com_acento_e_emoji() {
        let t = chars("é😀a");
        assert_eq!(to_bytes(&t, 2), 6);
        assert_eq!(to_chars("é😀a", 6), 2);
    }
}
