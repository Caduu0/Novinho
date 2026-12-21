//! Aba Melhorias do painel admin: caderno de pedidos de melhoria em lotes (mesmo modelo do Bobcon).
//! Os pedidos e os prints ficam no servidor; daqui sai o lote (textos + prints) para uma pasta do
//! projeto e o prompt que abre o assistente.
use std::cell::RefCell;
use std::collections::BTreeMap;

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use novinho_client_core::prefs::PromptTpl;
use novinho_proto::{Id, Improvement, ImprovementFile, ImprovementsList};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use super::*;

/// A resposta de um salvamento só fecha o editor se ele ainda mostra o mesmo pedido com o mesmo
/// texto. Se abri outro (ou continuei digitando), nada se perde.
fn closes_editor(editing: &str, text: &str, saved: Id, sent: &str) -> bool {
    editing == saved.to_string() && text == sent
}

#[cfg(test)]
mod tests {
    use super::{build_prompt, closes_editor, fill, PromptTpl};

    #[test]
    fn prompt_keys_are_replaced_once() {
        assert_eq!(fill("{lote}-{x}-{texto}", &[("lote", "5"), ("texto", "{lote}")]), "5-{x}-{lote}");
    }

    #[test]
    fn edited_template_wins_over_the_default() {
        let item = novinho_proto::Improvement { id: 1, body: "a  b".into(), kind: "bug".into(), area: Some("Chat".into()), batch: None, sent_at: None, author: String::new(), created_at: 0, updated_at: 0, files: Vec::new(), removed_prints: 0 };
        let tpl = PromptTpl { prefix: "Lote {lote} ({quantidade})".into(), item: "{numero}) {tipo}/{area}: {texto} {prints}".into(), suffix: "fim".into(), ..Default::default() };
        assert_eq!(build_prompt(&tpl, &[item], 7, true, usize::MAX), "Lote 7 (1)\n\n1) Bug/Chat: a b\n\nfim");
    }

    #[test]
    fn late_answer_never_closes_another_edit() {
        assert!(closes_editor("7", "texto", 7, "texto"));
        assert!(!closes_editor("8", "outro", 7, "texto"));
        assert!(!closes_editor("7", "texto e mais", 7, "texto"));
    }
}

/// 0 bug, 1 melhoria, 2 urgente (antigo, sem tipo), 3 bug urgente, 4 melhoria urgente.
const KINDS: [&str; 5] = ["bug", "melhoria", "urgente", "bug_urgente", "melhoria_urgente"];

const KIND_LABEL: [&str; 5] = ["Bug", "Melhoria", "Urgente", "Bug urgente", "Melhoria urgente"];
const MAX_PRINT: usize = 6 * 1024 * 1024;

struct PendingPrint {
    id: u64,
    name: String,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct St {
    list: Option<ImprovementsList>,
    expanded: HashSet<i32>,
    pending: Vec<PendingPrint>,
    next_pending: u64,
}

static ST: OnceLock<Mutex<St>> = OnceLock::new();
static FILES: OnceLock<Mutex<HashMap<Id, Arc<Vec<u8>>>>> = OnceLock::new();

fn st() -> &'static Mutex<St> {
    ST.get_or_init(Default::default)
}
fn files() -> &'static Mutex<HashMap<Id, Arc<Vec<u8>>>> {
    FILES.get_or_init(Default::default)
}

#[derive(Clone)]
enum Zoom {
    Saved(Id, String),
    Pending(u64),
}

/// Os prints que estão abertos na ampliação e qual deles está na tela.
static ZOOM: Mutex<(Vec<Zoom>, usize)> = Mutex::new((Vec::new(), 0));

fn show_zoom(c: &Ctx) {
    let (current, place) = {
        let z = ZOOM.lock().unwrap();
        let place = if z.0.len() > 1 { format!("{} de {}", z.1 + 1, z.0.len()) } else { String::new() };
        (z.0.get(z.1).cloned(), place)
    };
    let found = match current {
        Some(Zoom::Saved(id, name)) => files().lock().unwrap().get(&id).cloned().map(|b| (name, b)),
        Some(Zoom::Pending(id)) => st().lock().unwrap().pending.iter().find(|p| p.id == id).map(|p| (p.name.clone(), Arc::new(p.bytes.clone()))),
        None => return,
    };
    let Some((name, bytes)) = found else {
        c.toast(false, "O print ainda está carregando.");
        return;
    };
    let (Some(w), Some(img)) = (c.ui.upgrade(), to_image(&bytes, 2400)) else { return };
    let im = w.global::<Improve>();
    im.set_zoom(img);
    im.set_zoom_name(name.into());
    im.set_zoom_place(place.into());
    im.set_zoom_open(true);
}

thread_local! {
    /// Miniaturas já montadas (só na thread da interface): id do print -> imagem.
    static THUMBS: RefCell<HashMap<Id, slint::Image>> = Default::default();
    static PTHUMBS: RefCell<HashMap<u64, slint::Image>> = Default::default();
}

fn kind_index(k: &str) -> i32 {
    // "novo" e "visual" (até a 0.8.6) aparecem como Melhoria
    KINDS.iter().position(|x| *x == k).unwrap_or(1) as i32
}
fn kind_name(i: i32) -> &'static str {
    KINDS.get(i as usize).copied().unwrap_or("melhoria")
}
/// Tipo da tela (0 Bug, 1 Melhoria) + "Urgente" ligado.
fn kind_of(base: i32, urgent: bool) -> &'static str {
    kind_name(if base == 0 { if urgent { 3 } else { 0 } } else if urgent { 4 } else { 1 })
}

/// Imagem do Slint a partir dos bytes (reduzida para no máximo `max` px no lado maior).
fn to_image(bytes: &[u8], max: u32) -> Option<slint::Image> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > max || img.height() > max { img.thumbnail(max, max) } else { img };
    let rgba = img.to_rgba8();
    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(rgba.width(), rgba.height());
    buf.make_mut_bytes().copy_from_slice(rgba.as_raw());
    Some(slint::Image::from_rgba8(buf))
}

fn file_row(f: &ImprovementFile) -> ImpFile {
    let thumb = THUMBS.with(|t| {
        if let Some(i) = t.borrow().get(&f.id) {
            return Some(i.clone());
        }
        let bytes = files().lock().unwrap().get(&f.id).cloned()?;
        let img = to_image(&bytes, 360)?;
        t.borrow_mut().insert(f.id, img.clone());
        Some(img)
    });
    ImpFile {
        id: f.id.to_string().into(),
        name: f.name.clone().into(),
        has_thumb: thumb.is_some(),
        thumb: thumb.unwrap_or_default(),
    }
}

fn item_row(it: &Improvement) -> ImpItem {
    ImpItem {
        id: it.id.to_string().into(),
        body: it.body.clone().into(),
        fmt: crate::richtext::has_format(&it.body),
        styled: if crate::richtext::has_format(&it.body) { crate::richtext::styled(&crate::richtext::parse(&it.body)) } else { Default::default() },
        kind: kind_index(&it.kind),
        author: it.author.clone().into(),
        area: it.area.clone().unwrap_or_default().into(),
        time: format_local(it.created_at, "%H:%M").into(),
        batch: it.batch.unwrap_or(0),
        removed: it.removed_prints,
        files: ModelRc::new(VecModel::from(it.files.iter().map(file_row).collect::<Vec<_>>())),
    }
}

pub(super) fn format_local(ms: i64, fmt: &str) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format(fmt).to_string()).unwrap_or_default()
}

fn day_label(ms: i64) -> String {
    let key = |m: i64| format_local(m, "%Y-%m-%d");
    let now = chrono::Local::now().timestamp_millis();
    if key(ms) == key(now) {
        "Hoje".into()
    } else if key(ms) == key(now - 86_400_000) {
        "Ontem".into()
    } else {
        format_local(ms, "%d/%m/%Y")
    }
}

fn plural(n: usize) -> String {
    format!("{n} {}", if n == 1 { "pedido" } else { "pedidos" })
}

/// Monta a tela a partir do que está guardado (só na thread da interface).
pub fn apply(w: &MainWindow) {
    let im = w.global::<Improve>();
    let (list, expanded, pending) = {
        let s = st().lock().unwrap();
        (s.list.clone(), s.expanded.clone(), s.pending.iter().map(|p| (p.id, p.name.clone(), p.bytes.clone())).collect::<Vec<_>>())
    };
    let pend_rows: Vec<ImpFile> = pending
        .iter()
        .map(|(id, name, bytes)| {
            let thumb = PTHUMBS.with(|t| {
                if let Some(i) = t.borrow().get(id) {
                    return Some(i.clone());
                }
                let img = to_image(bytes, 360)?;
                t.borrow_mut().insert(*id, img.clone());
                Some(img)
            });
            ImpFile { id: id.to_string().into(), name: name.clone().into(), has_thumb: thumb.is_some(), thumb: thumb.unwrap_or_default() }
        })
        .collect();
    im.set_pending(model(pend_rows));
    let Some(list) = list else { return };
    let mut rows: Vec<ImpRow> = Vec::new();
    let mut sent: BTreeMap<i32, Vec<&Improvement>> = BTreeMap::new();
    let mut open: Vec<&Improvement> = Vec::new();
    for it in &list.items {
        match it.batch {
            Some(n) => sent.entry(n).or_default().push(it),
            None => open.push(it),
        }
    }
    for (n, its) in &sent {
        let when = its.first().and_then(|i| i.sent_at).map(|t| format!(" · {}", day_label(t))).unwrap_or_default();
        let exp = expanded.contains(n);
        rows.push(ImpRow { rk: 2, label: format!("Lote {n} aplicado · {}{when}", plural(its.len())).into(), batch: *n, expanded: exp, it: ImpItem::default() });
        if exp {
            for it in its {
                rows.push(ImpRow { rk: 1, label: SharedString::new(), batch: *n, expanded: false, it: item_row(it) });
            }
        }
    }
    let mut last = String::new();
    for it in &open {
        let day = format_local(it.created_at, "%Y-%m-%d");
        if day != last {
            rows.push(ImpRow { rk: 0, label: day_label(it.created_at).into(), batch: 0, expanded: false, it: ImpItem::default() });
            last = day;
        }
        rows.push(ImpRow { rk: 1, label: SharedString::new(), batch: 0, expanded: false, it: item_row(it) });
    }
    if !open.is_empty() {
        rows.push(ImpRow { rk: 3, label: format!("Lote {} aberto · {}", list.next_batch, plural(open.len())).into(), batch: 0, expanded: false, it: ImpItem::default() });
    }
    im.set_rows(model(rows));
    im.set_open_count(open.len() as i32);
    im.set_next_batch(list.next_batch);
    im.set_loading(false);
}

fn apply_async(c: &Ctx) {
    let _ = c.ui.upgrade_in_event_loop(|w| apply(&w));
}

/// Baixa os prints que ainda não temos (miniaturas e ampliação).
fn fetch_missing(c: &Ctx, api: &Api) {
    let ids: Vec<Id> = {
        let s = st().lock().unwrap();
        let have = files().lock().unwrap();
        s.list.iter().flat_map(|l| l.items.iter()).flat_map(|i| i.files.iter()).map(|f| f.id).filter(|id| !have.contains_key(id)).collect()
    };
    if ids.is_empty() {
        return;
    }
    for id in ids {
        if let Ok(b) = api.fetch_improvement_file(id) {
            files().lock().unwrap().insert(id, Arc::new(b));
        }
    }
    apply_async(c);
}

/// Carrega os pedidos (chamar numa thread).
pub fn load_blocking(c: &Ctx, api: &Api) {
    match api.improvements() {
        Ok(l) => {
            st().lock().unwrap().list = Some(l);
            apply_async(c);
            fetch_missing(c, api);
        }
        Err(e) => {
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Improve>().set_loading(false));
            c.toast(false, e);
        }
    }
}

fn set_busy(c: &Ctx, on: bool) {
    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Improve>().set_busy(on));
}

fn guess_ok(bytes: &[u8]) -> bool {
    image::guess_format(bytes).is_ok()
}

fn push_pending(c: &Ctx, name: String, bytes: Vec<u8>) -> Result<(), String> {
    if bytes.len() > MAX_PRINT {
        return Err("Print grande demais (máximo 6 MB).".into());
    }
    if !guess_ok(&bytes) {
        return Err("Formato inválido (use PNG, JPEG, GIF ou WebP).".into());
    }
    {
        let mut s = st().lock().unwrap();
        if s.pending.len() >= 12 {
            return Err("Até 12 prints por pedido.".into());
        }
        s.next_pending += 1;
        let id = s.next_pending;
        s.pending.push(PendingPrint { id, name, bytes });
    }
    apply_async(c);
    Ok(())
}

fn stamp_name() -> String {
    format!("print-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S%3f"))
}

/// Imagem na área de transferência, já em PNG.
fn clipboard_png() -> Option<Vec<u8>> {
    let img = arboard::Clipboard::new().ok()?.get_image().ok()?;
    let rgba = image::RgbaImage::from_raw(img.width as u32, img.height as u32, img.bytes.into_owned())?;
    let mut out = std::io::Cursor::new(Vec::new());
    rgba.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

fn ext_of(f: &ImprovementFile) -> &'static str {
    match f.mime.as_str() {
        "image/jpeg" => "jpg",
        "image/gif" => "gif",
        "image/webp" => "webp",
        _ => "png",
    }
}

fn print_name(item: usize, file: usize, f: &ImprovementFile) -> String {
    format!("pedido-{:02}-print-{}.{}", item + 1, file + 1, ext_of(f))
}

fn head(it: &Improvement) -> String {
    let k = KIND_LABEL[kind_index(&it.kind) as usize];
    match &it.area {
        Some(a) if !a.is_empty() => format!("{k} · {a}"),
        _ => k.to_string(),
    }
}

fn lote_markdown(items: &[Improvement], batch: i32) -> String {
    let mut out = vec![
        format!("# Melhorias do Novinho — lote {batch}"),
        String::new(),
        format!("Gerado em {} · {}.", chrono::Local::now().format("%d/%m/%Y %H:%M"), plural(items.len())),
        String::new(),
    ];
    for (i, it) in items.iter().enumerate() {
        out.push(format!("## {}. [{}]", i + 1, head(it)));
        out.push(String::new());
        out.push(if it.body.is_empty() { "_(sem texto, veja os prints)_".to_string() } else { it.body.clone() });
        out.push(String::new());
        for (k, f) in it.files.iter().enumerate() {
            out.push(format!("![print {} do pedido {}]({})", k + 1, i + 1, print_name(i, k, f)));
            out.push(String::new());
        }
    }
    out.join("\n")
}

fn clip(s: &str, n: usize) -> String {
    if s.chars().count() > n {
        format!("{}…", s.chars().take(n).collect::<String>().trim_end())
    } else {
        s.to_string()
    }
}

const PREFIX: &str = "Aplique no Novinho (este projeto) o lote {lote} de melhorias que anotei na aba Melhorias do painel admin.\n\n{onde}\n\n{quantidade} pedido(s) no lote:";
const PLACE: &str = "Leia primeiro a pasta melhorias/lote-{lote}/ deste projeto: lote.md tem os textos completos e os arquivos pedido-NN-print-N.png são os prints (abra e olhe cada um, eles mostram exatamente o que eu quero).";
const ITEM: &str = "{numero}. [{tipo}] {texto} {prints}";
const SUFFIX: &str = "Como trabalhar:\n- ANTES de começar qualquer coisa, rode `git pull` para garantir que o código local está igual ao do GitHub (se houver mudanças não salvas, use `git pull --rebase --autostash`).\n- Siga as convenções do projeto (migrations só aditivas, testes, versão).\n- Faça um pedido por vez. Se algum estiver ambíguo, escolha a opção mais simples e me avise.\n- No fim, diga por número o que foi feito e o que ficou de fora.";
const NOT_SAVED: &str = "Os textos completos estão abaixo. Se existirem prints, eles não foram gravados na pasta do projeto (confira o destino na aba Melhorias).";

/// O modelo com os campos vazios trocados pelo padrão.
fn filled(t: &PromptTpl) -> PromptTpl {
    let or = |v: &str, d: &str| if v.trim().is_empty() { d.to_string() } else { v.to_string() };
    PromptTpl { prefix: or(&t.prefix, PREFIX), place: or(&t.place, PLACE), item: or(&t.item, ITEM), suffix: or(&t.suffix, SUFFIX) }
}

/// Troca as chaves `{nome}` numa passada só: uma chave escrita dentro do texto do pedido fica como está.
fn fill(template: &str, vars: &[(&str, &str)]) -> String {
    let mut out = String::new();
    let mut rest = template;
    while let Some(i) = rest.find('{') {
        out.push_str(&rest[..i]);
        rest = &rest[i..];
        match vars.iter().find(|(k, _)| rest[1..].strip_prefix(k).is_some_and(|r| r.starts_with('}'))) {
            Some((k, v)) => {
                out.push_str(v);
                rest = &rest[k.len() + 2..];
            }
            None => {
                out.push('{');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn build_prompt(tpl: &PromptTpl, items: &[Improvement], batch: i32, with_files: bool, clip_len: usize) -> String {
    let t = filled(tpl);
    let (lote, total) = (batch.to_string(), items.len().to_string());
    let onde = if with_files { fill(&t.place, &[("lote", &lote), ("quantidade", &total)]) } else { NOT_SAVED.to_string() };
    let common = [("lote", lote.as_str()), ("quantidade", total.as_str()), ("onde", onde.as_str())];
    let list = if clip_len == 0 {
        String::new()
    } else {
        items
            .iter()
            .enumerate()
            .map(|(i, it)| {
                let body = it.body.split_whitespace().collect::<Vec<_>>().join(" ");
                let body = if body.is_empty() { "(só print)".to_string() } else { clip(&body, clip_len) };
                let prints = match it.files.len() {
                    0 => String::new(),
                    1 => "(1 print)".to_string(),
                    n => format!("({n} prints)"),
                };
                let number = (i + 1).to_string();
                let mut vars = common.to_vec();
                vars.extend([
                    ("numero", number.as_str()),
                    ("tipo", KIND_LABEL[kind_index(&it.kind) as usize]),
                    ("area", it.area.as_deref().unwrap_or_default()),
                    ("texto", body.as_str()),
                    ("prints", prints.as_str()),
                ]);
                fill(&t.item, &vars).trim_end().to_string()
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    [fill(&t.prefix, &common), list, fill(&t.suffix, &common)].into_iter().filter(|p| !p.is_empty()).collect::<Vec<_>>().join("\n\n")
}

fn pct(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

/// O app do assistente aceita ~14 mil caracteres no link; passou disso, o resumo encurta (o lote.md continua completo).
fn fit_prompt(tpl: &PromptTpl, items: &[Improvement], batch: i32, with_files: bool) -> String {
    for n in [usize::MAX, 280, 120, 50] {
        let p = build_prompt(tpl, items, batch, with_files, n);
        if pct(&p).len() <= 11000 {
            return p;
        }
    }
    build_prompt(tpl, items, batch, with_files, 0)
}

fn open_url(url: &str) {
    let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
}

/// Grava o lote, copia o prompt e (se pedido) abre o assistente.
fn ask(c: &Ctx, mode: i32) {
    let Some(api) = c.api() else { return };
    let (open, next): (Vec<Improvement>, i32) = {
        let s = st().lock().unwrap();
        match &s.list {
            Some(l) => (l.items.iter().filter(|i| i.batch.is_none()).cloned().collect(), l.next_batch),
            None => (Vec::new(), 1),
        }
    };
    if open.is_empty() {
        c.toast(false, "Nenhum pedido aberto. Escreva um primeiro.");
        return;
    }
    set_busy(c, true);
    let c = c.clone();
    thread::spawn(move || {
        let path = c.prefs.lock().unwrap().improve_path.clone();
        let root = std::path::PathBuf::from(&path);
        let mut saved = false;
        let mut note = String::new();
        if root.is_dir() {
            let dir = root.join("melhorias").join(format!("lote-{next}"));
            let res: Result<(), String> = (|| {
                std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
                std::fs::write(dir.join("lote.md"), lote_markdown(&open, next)).map_err(|e| e.to_string())?;
                for (i, it) in open.iter().enumerate() {
                    for (k, f) in it.files.iter().enumerate() {
                        let cached = files().lock().unwrap().get(&f.id).cloned();
                        let bytes = match cached {
                            Some(b) => b,
                            None => {
                                let b = Arc::new(api.fetch_improvement_file(f.id)?);
                                files().lock().unwrap().insert(f.id, b.clone());
                                b
                            }
                        };
                        std::fs::write(dir.join(print_name(i, k, f)), bytes.as_slice()).map_err(|e| e.to_string())?;
                    }
                }
                Ok(())
            })();
            match res {
                Ok(()) => saved = true,
                Err(e) => note = format!(" Não consegui gravar a pasta: {e}."),
            }
        } else {
            note = " A pasta do projeto não existe: confira em Destino. O prompt segue sem os prints.".into();
        }
        let tpl = c.prefs.lock().unwrap().prompt.clone();
        let prompt = fit_prompt(&tpl, &open, next, saved);
        let copied = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(prompt.clone())).is_ok();
        let where_ = if saved { format!("Lote {next} gravado em melhorias/lote-{next}.") } else { format!("Prompt do lote {next} pronto.{note}") };
        match mode {
            2 => c.toast(copied, format!("{where_} {}", if copied { "Prompt copiado." } else { "Não consegui copiar o prompt." })),
            _ => {
                open_url(&format!("claude://code/new?q={}&folder={}", pct(&prompt), pct(&path)));
                c.toast(true, format!("{where_} Abrindo o Claude{}.", if copied { " (prompt também copiado)" } else { "" }));
            }
        }
        set_busy(&c, false);
    });
}

/// Fecha o lote aberto (chamar numa thread, com a confirmação já dada).
pub fn close_batch(c: &Ctx, api: &Api) {
    match api.close_improvements() {
        Ok(r) => {
            c.toast(true, format!("Lote {} fechado.", r.batch));
            load_blocking(c, api);
        }
        Err(e) => c.toast(false, e),
    }
}

/// Exclui um pedido (chamar numa thread, com a confirmação já dada).
pub fn delete(c: &Ctx, api: &Api, id: Id) {
    match api.delete_improvement(id) {
        Ok(()) => {
            c.toast(true, "Pedido excluído.");
            load_blocking(c, api);
        }
        Err(e) => c.toast(false, e),
    }
}

fn confirm(w: &MainWindow, kind: i32, title: &str, text: &str, button: &str, arg: &str) {
    let a = w.global::<Admin>();
    a.set_confirm_title(title.into());
    a.set_confirm_button(button.into());
    a.set_confirm_text(text.into());
    a.set_confirm_arg(arg.into());
    a.set_confirm(kind);
}

fn upload_files(c: &Ctx, api: &Api, id: Id, prints: &[(String, Vec<u8>)]) {
    for (name, bytes) in prints {
        if let Err(e) = api.add_improvement_file(id, name, bytes) {
            c.toast(false, e);
        }
    }
}

fn set_prompt_fields(w: &MainWindow, t: &PromptTpl) {
    let im = w.global::<Improve>();
    im.set_prompt_prefix(t.prefix.as_str().into());
    im.set_prompt_place(t.place.as_str().into());
    im.set_prompt_item(t.item.as_str().into());
    im.set_prompt_suffix(t.suffix.as_str().into());
}

fn prompt_fields(w: &MainWindow) -> PromptTpl {
    let im = w.global::<Improve>();
    PromptTpl {
        prefix: im.get_prompt_prefix().into(),
        place: im.get_prompt_place().into(),
        item: im.get_prompt_item().into(),
        suffix: im.get_prompt_suffix().into(),
    }
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let im = window.global::<Improve>();
    im.set_path(ctx.prefs.lock().unwrap().improve_path.clone().into());

    let c = ctx.clone();
    im.on_send(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let im = w.global::<Improve>();
        if im.get_busy() {
            return;
        }
        let (body, kind, area) = (im.get_body().to_string(), kind_of(im.get_kind(), im.get_urgent()), im.get_area().to_string());
        let prints: Vec<(String, Vec<u8>)> = {
            let s = st().lock().unwrap();
            s.pending.iter().map(|p| (p.name.clone(), p.bytes.clone())).collect()
        };
        if body.trim().is_empty() && prints.is_empty() {
            return;
        }
        let Some(api) = c.api() else { return };
        im.set_busy(true);
        let c = c.clone();
        thread::spawn(move || {
            match api.add_improvement(&body, kind, &area) {
                Ok(it) => {
                    upload_files(&c, &api, it.id, &prints);
                    st().lock().unwrap().pending.clear();
                    let _ = c.ui.upgrade_in_event_loop(|w| {
                        let im = w.global::<Improve>();
                        im.set_body("".into());
                        im.set_area("".into());
                        // acabei de enviar: a conversa vai para o fim, onde o pedido apareceu
                        im.set_follow(true);
                    });
                    load_blocking(&c, &api);
                }
                Err(e) => c.toast(false, e),
            }
            set_busy(&c, false);
        });
    });

    let c = ctx.clone();
    im.on_attach(move || {
        let c = c.clone();
        thread::spawn(move || {
            let Some(path) = extras::pick_file() else { return };
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(stamp_name);
            match std::fs::read(&path) {
                Ok(b) => {
                    if let Err(e) = push_pending(&c, name, b) {
                        c.toast(false, e);
                    }
                }
                Err(e) => c.toast(false, e.to_string()),
            }
        });
    });

    let c = ctx.clone();
    im.on_paste(move || match clipboard_png() {
        Some(png) => {
            if let Err(e) = push_pending(&c, stamp_name(), png) {
                c.toast(false, e);
            }
            true
        }
        None => false,
    });

    let c = ctx.clone();
    im.on_paste_edit(move |id| {
        let Some(png) = clipboard_png() else { return false };
        let (Some(api), Ok(id)) = (c.api(), id.parse::<Id>()) else { return false };
        let c = c.clone();
        thread::spawn(move || {
            upload_files(&c, &api, id, &[(stamp_name(), png)]);
            load_blocking(&c, &api);
        });
        true
    });

    let c = ctx.clone();
    im.on_drop_pending(move |id| {
        if let Ok(id) = id.parse::<u64>() {
            st().lock().unwrap().pending.retain(|p| p.id != id);
            PTHUMBS.with(|t| t.borrow_mut().remove(&id));
            apply_async(&c);
        }
    });

    let c = ctx.clone();
    im.on_save_edit(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let im = w.global::<Improve>();
        let (Ok(id), Some(api)) = (im.get_edit_id().parse::<Id>(), c.api()) else { return };
        if im.get_busy() {
            return; // já está salvando (clique duplo)
        }
        let (body, kind, area) = (im.get_edit_body().to_string(), kind_of(im.get_edit_kind(), im.get_edit_urgent()), im.get_edit_area().to_string());
        im.set_busy(true);
        let c = c.clone();
        thread::spawn(move || {
            match api.update_improvement(id, &body, kind, &area) {
                // a edição só fecha quando o servidor confirma; com erro, o texto continua ali
                Ok(_) => {
                    let sent = body.clone();
                    let _ = c.ui.upgrade_in_event_loop(move |w| {
                        let im = w.global::<Improve>();
                        if closes_editor(&im.get_edit_id(), &im.get_edit_body(), id, &sent) {
                            im.set_edit_id("".into());
                        }
                    });
                    c.toast(true, "Pedido salvo.");
                    load_blocking(&c, &api);
                }
                Err(e) => c.toast(false, e),
            }
            set_busy(&c, false);
        });
    });

    let c = ctx.clone();
    im.on_attach_to(move |id| {
        let (Ok(id), Some(api)) = (id.parse::<Id>(), c.api()) else { return };
        let c = c.clone();
        thread::spawn(move || {
            let Some(path) = extras::pick_file() else { return };
            let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(stamp_name);
            match std::fs::read(&path) {
                Ok(b) if b.len() <= MAX_PRINT && guess_ok(&b) => {
                    upload_files(&c, &api, id, &[(name, b)]);
                    load_blocking(&c, &api);
                }
                Ok(_) => c.toast(false, "Use uma imagem PNG, JPEG, GIF ou WebP de até 6 MB."),
                Err(e) => c.toast(false, e.to_string()),
            }
        });
    });

    let c = ctx.clone();
    im.on_remove_file(move |item, file| {
        let (Ok(item), Ok(file), Some(api)) = (item.parse::<Id>(), file.parse::<Id>(), c.api()) else { return };
        let c = c.clone();
        thread::spawn(move || {
            match api.delete_improvement_file(item, file) {
                Ok(()) => load_blocking(&c, &api),
                Err(e) => c.toast(false, e),
            }
        });
    });

    let c = ctx.clone();
    im.on_ask_delete(move |id| {
        if let Some(w) = c.ui.upgrade() {
            confirm(&w, 7, "Excluir pedido", "Excluir este pedido? Os prints dele também serão apagados.", "Excluir", id.as_str());
        }
    });

    let c = ctx.clone();
    im.on_ask_close(move || {
        if let Some(w) = c.ui.upgrade() {
            let n = w.global::<Improve>().get_open_count();
            let text = format!("Marcar {n} {} como aplicados? Eles vão para o histórico do lote e os prints vão para a Lixeira.", if n == 1 { "pedido" } else { "pedidos" });
            confirm(&w, 6, "Marcar como aplicado", &text, "Marcar como aplicado", "");
        }
    });

    let c = ctx.clone();
    im.on_reopen(move |id| {
        let (Ok(id), Some(api)) = (id.parse::<Id>(), c.api()) else { return };
        let c = c.clone();
        thread::spawn(move || {
            match api.reopen_improvement(id) {
                Ok(_) => {
                    c.toast(true, "Pedido voltou para o lote aberto.");
                    load_blocking(&c, &api);
                }
                Err(e) => c.toast(false, e),
            }
        });
    });

    let c = ctx.clone();
    im.on_copy(move |id| {
        let body = id
            .parse::<Id>()
            .ok()
            .and_then(|id| st().lock().unwrap().list.as_ref().and_then(|l| l.items.iter().find(|i| i.id == id).map(|i| i.body.clone())))
            .unwrap_or_default();
        let ok = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(body)).is_ok();
        c.toast(ok, if ok { "Texto copiado." } else { "Não foi possível copiar." });
    });

    let c = ctx.clone();
    im.on_toggle_batch(move |n| {
        {
            let mut s = st().lock().unwrap();
            if !s.expanded.remove(&n) {
                s.expanded.insert(n);
            }
        }
        if let Some(w) = c.ui.upgrade() {
            apply(&w);
        }
    });

    let c = ctx.clone();
    im.on_ask(move |mode| ask(&c, mode));

    // abre o print junto com os outros do mesmo pedido, para passar de um para o outro
    let c = ctx.clone();
    im.on_open_zoom(move |id, _| {
        let Ok(id) = id.parse::<Id>() else { return };
        let album: Vec<Zoom> = {
            let s = st().lock().unwrap();
            let item = s.list.as_ref().and_then(|l| l.items.iter().find(|i| i.files.iter().any(|f| f.id == id)));
            item.map(|i| i.files.iter().map(|f| Zoom::Saved(f.id, f.name.clone())).collect()).unwrap_or_default()
        };
        let index = album.iter().position(|z| matches!(z, Zoom::Saved(x, _) if *x == id)).unwrap_or(0);
        *ZOOM.lock().unwrap() = (album, index);
        show_zoom(&c);
    });

    let c = ctx.clone();
    im.on_open_pending_zoom(move |id| {
        let Ok(id) = id.parse::<u64>() else { return };
        let album: Vec<Zoom> = st().lock().unwrap().pending.iter().map(|p| Zoom::Pending(p.id)).collect();
        let index = album.iter().position(|z| matches!(z, Zoom::Pending(x) if *x == id)).unwrap_or(0);
        *ZOOM.lock().unwrap() = (album, index);
        show_zoom(&c);
    });

    let c = ctx.clone();
    im.on_zoom_step(move |step| {
        {
            let mut z = ZOOM.lock().unwrap();
            let n = z.0.len() as i32;
            if n < 2 {
                return;
            }
            z.1 = (z.1 as i32 + step).rem_euclid(n) as usize;
        }
        show_zoom(&c);
    });

    let c = ctx.clone();
    im.on_open_prompt(move || {
        let Some(w) = c.ui.upgrade() else { return };
        set_prompt_fields(&w, &filled(&c.prefs.lock().unwrap().prompt));
        w.global::<Improve>().set_prompt_open(true);
    });

    let c = ctx.clone();
    im.on_default_prompt(move || {
        if let Some(w) = c.ui.upgrade() {
            set_prompt_fields(&w, &filled(&PromptTpl::default()));
        }
    });

    let c = ctx.clone();
    im.on_save_prompt(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let typed = prompt_fields(&w);
        {
            let mut p = c.prefs.lock().unwrap();
            // o que está igual ao padrão não é gravado: assim ele acompanha o padrão novo
            let keep = |v: String, d: &str| if v == d { String::new() } else { v };
            p.prompt = PromptTpl { prefix: keep(typed.prefix, PREFIX), place: keep(typed.place, PLACE), item: keep(typed.item, ITEM), suffix: keep(typed.suffix, SUFFIX) };
            save_prefs(&p);
        }
        w.global::<Improve>().set_prompt_open(false);
        c.toast(true, "Prompt salvo.");
    });

    // prévia com os pedidos abertos (ou um de exemplo)
    let c = ctx.clone();
    im.on_preview_prompt(move |prefix, place, item, suffix| {
        let tpl = PromptTpl { prefix: prefix.into(), place: place.into(), item: item.into(), suffix: suffix.into() };
        let (mut open, next): (Vec<Improvement>, i32) = {
            let s = st().lock().unwrap();
            match &s.list {
                Some(l) => (l.items.iter().filter(|i| i.batch.is_none()).cloned().collect(), l.next_batch),
                None => (Vec::new(), 1),
            }
        };
        let _ = &c;
        if open.is_empty() {
            open.push(Improvement { id: 0, body: "Exemplo de pedido".into(), kind: "melhoria".into(), area: None, batch: None, sent_at: None, author: String::new(), created_at: 0, updated_at: 0, files: Vec::new(), removed_prints: 0 });
        }
        build_prompt(&tpl, &open, next, true, usize::MAX).into()
    });

    let c = ctx.clone();
    im.on_save_path(move |p| {
        let mut pr = c.prefs.lock().unwrap();
        let p = p.trim();
        pr.improve_path = if p.is_empty() { novinho_client_core::prefs::default_improve_path() } else { p.to_string() };
        save_prefs(&pr);
        drop(pr);
        c.toast(true, "Destino salvo.");
    });
}
