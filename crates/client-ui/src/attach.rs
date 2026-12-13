//! Anexos do chat: escolher (botão, Ctrl+V ou arrastar), comprimir, enviar, mostrar, ampliar e salvar.
//! O app nunca abre um arquivo recebido: só salva onde a pessoa escolher.

use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex, OnceLock,
    },
    thread,
    time::Duration,
};

use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ImageFormat};
use novinho_proto::{
    check_upload, clean_file_name, image_mime, AttachRejected, Attachment, Id, Message, ATTACH_BATCH_BYTES, ATTACH_BATCH_MAX,
    ATTACH_MAX,
};
use slint::{winit_030::winit::event::WindowEvent, winit_030::EventResult, winit_030::WinitWindowAccessor, ComponentHandle};

use super::*;

// ---------------------------------------------------------------- preparar

/// Imagem grande demais para ler (uma imagem minúscula no disco pode ocupar gigabytes aberta).
const MAX_SIDE: u32 = 12_000;
const MAX_ALLOC: u64 = 256 * 1024 * 1024;
/// Acima disso nem lemos o arquivo do disco.
const READ_MAX: u64 = 100 * 1024 * 1024;

/// Abre uma imagem com limites de tamanho e memória.
pub fn decode_safe(bytes: &[u8]) -> Option<DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format().ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    reader.decode().ok()
}

/// Reduz qualidade e tamanho até caber em `max` bytes. Imagem com transparência continua PNG.
fn shrink(img: &DynamicImage, max: usize) -> Option<(Vec<u8>, &'static str)> {
    let see_through = img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p.0[3] < 250);
    let mut cur = if img.width() > 3840 || img.height() > 3840 { img.thumbnail(3840, 3840) } else { img.clone() };
    for _ in 0..16 {
        if see_through {
            let mut out = Cursor::new(Vec::new());
            cur.to_rgba8().write_to(&mut out, ImageFormat::Png).ok()?;
            if out.get_ref().len() <= max {
                return Some((out.into_inner(), "png"));
            }
        } else {
            let rgb = cur.to_rgb8();
            for quality in [88u8, 76, 62] {
                let mut out = Vec::new();
                JpegEncoder::new_with_quality(&mut out, quality).encode_image(&rgb).ok()?;
                if out.len() <= max {
                    return Some((out, "jpg"));
                }
            }
        }
        let (w, h) = ((cur.width() * 4 / 5).max(1), (cur.height() * 4 / 5).max(1));
        cur = cur.resize(w, h, FilterType::Triangle);
    }
    None
}

/// O que vai ser enviado de fato: (nome, bytes). Sem "Ignorar limites", imagem grande é comprimida;
/// GIF e arquivo grandes, e programas, são recusados.
pub fn prepare(name: &str, bytes: Vec<u8>, unlimited: bool) -> Result<(String, Vec<u8>), String> {
    let name = clean_file_name(name);
    let squeezable = matches!(image_mime(&bytes), Some("image/png" | "image/jpeg" | "image/webp"));
    if !unlimited && squeezable && bytes.len() > ATTACH_MAX {
        // programa disfarçado de imagem continua barrado
        check_upload(&name, 1, false).map_err(sentence)?;
        let img = decode_safe(&bytes).ok_or("Não consegui abrir essa imagem para comprimir.")?;
        let (small, ext) = shrink(&img, ATTACH_MAX).ok_or("Não consegui comprimir a imagem até 2 MB.")?;
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(s, _)| s);
        return Ok((clean_file_name(&format!("{stem}.{ext}")), small));
    }
    if !unlimited && bytes.starts_with(b"GIF8") && bytes.len() > ATTACH_MAX {
        return Err("GIF maior que 2 MB não pode ser enviado.".into());
    }
    check_upload(&name, bytes.len(), unlimited).map_err(sentence)?;
    Ok((name, bytes))
}

/// "arquivo maior que 2 MB" -> "Arquivo maior que 2 MB."
fn sentence(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        Some(first) => format!("{}{}.", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

pub fn size_text(bytes: i64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{:.1} MB", bytes as f64 / 1_048_576.0).replace('.', ",")
    }
}

// ---------------------------------------------------------------- imagens na tela

pub type Pixels = slint::SharedPixelBuffer<slint::Rgba8Pixel>;

fn pixels(img: &image::RgbaImage) -> Pixels {
    Pixels::clone_from_slice(img.as_raw(), img.width(), img.height())
}

/// Miniatura (primeiro quadro, se for GIF) que cabe em `w` x `h`.
pub fn thumbnail(bytes: &[u8], w: u32, h: u32) -> Option<Pixels> {
    let img = decode_safe(bytes)?;
    let img = if img.width() > w || img.height() > h { img.thumbnail(w, h) } else { img };
    Some(pixels(&img.to_rgba8()))
}

/// Quadros de um GIF já reduzidos, com o tempo de cada um (ms). Para nos primeiros 120.
fn gif_frames(bytes: &[u8]) -> Option<Vec<(Pixels, u32)>> {
    use image::{codecs::gif::GifDecoder, AnimationDecoder, ImageDecoder};
    let mut decoder = GifDecoder::new(Cursor::new(bytes)).ok()?;
    let (w, h) = decoder.dimensions();
    if w > MAX_SIDE || h > MAX_SIDE || w as u64 * h as u64 * 4 > MAX_ALLOC / 8 {
        return None;
    }
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(MAX_ALLOC);
    decoder.set_limits(limits).ok()?;
    let mut out = Vec::new();
    for frame in decoder.into_frames().take(120) {
        let frame = frame.ok()?;
        let (n, d) = frame.delay().numer_denom_ms();
        let img = DynamicImage::ImageRgba8(frame.into_buffer());
        let img = if img.width() > 800 || img.height() > 600 { img.thumbnail(800, 600) } else { img };
        out.push((pixels(&img.to_rgba8()), (n / d.max(1)).max(20)));
    }
    (!out.is_empty()).then_some(out)
}

/// Miniaturas do chat: id do anexo -> imagem (`None` = não deu para abrir).
static THUMBS: OnceLock<Mutex<HashMap<Id, Option<Pixels>>>> = OnceLock::new();
static LOADING: OnceLock<Mutex<HashSet<Id>>> = OnceLock::new();

fn thumbs() -> &'static Mutex<HashMap<Id, Option<Pixels>>> {
    THUMBS.get_or_init(Default::default)
}

/// Preenche os anexos de uma linha do chat: fotos (viram álbum) e arquivos (cartões embaixo).
/// Só na thread da interface.
pub fn fill_item(item: &mut MessageItem, atts: &[Attachment]) {
    let (photos, files) = rows(atts);
    item.photos = model(photos);
    item.files = model(files);
}

/// Os anexos prontos para a tela, separados em (fotos, arquivos). Só na thread da interface.
pub fn rows(atts: &[Attachment]) -> (Vec<AttItem>, Vec<AttItem>) {
    let cache = thumbs().lock().unwrap();
    let row = |a: &Attachment| {
        let mut r = AttItem {
            id: a.id.to_string().into(),
            image: a.image,
            removed: a.removed,
            gif: a.mime == "image/gif",
            name: a.name.as_str().into(),
            size: size_text(a.size).into(),
            // enquanto a miniatura não chega, reserva um espaço
            w: 240.0,
            h: 160.0,
            ..Default::default()
        };
        if let Some(Some(p)) = cache.get(&a.id) {
            (r.w, r.h) = (p.width() as f32, p.height() as f32);
            r.thumb = slint::Image::from_rgba8(p.clone());
            r.has_thumb = true;
        }
        r
    };
    let (photos, files): (Vec<&Attachment>, Vec<&Attachment>) = atts.iter().partition(|a| a.image);
    (photos.into_iter().map(row).collect(), files.into_iter().map(row).collect())
}

// ---------------------------------------------------------------- escolher e enviar

#[derive(Clone)]
struct Pending {
    /// Número do item na prévia (para remover um só).
    seq: u64,
    name: String,
    bytes: Arc<Vec<u8>>,
    preview: Option<Pixels>,
}

/// Os anexos escolhidos para a próxima mensagem. Nunca segurar esta trava junto com a de `Ctx::st`.
#[derive(Default)]
struct Tray {
    channel: Id,
    items: Vec<Pending>,
    /// Muda ao cancelar ou trocar de canal: um preparo antigo que termina depois é descartado.
    generation: u64,
    /// Quantos ainda estão sendo preparados.
    working: usize,
    /// O que ficou de fora desta escolha ("nome: motivo"), avisado quando o preparo termina.
    left_out: Vec<String>,
}

static TRAY: Mutex<Tray> =
    Mutex::new(Tray { channel: 0, items: Vec::new(), generation: 0, working: 0, left_out: Vec::new() });
static SEQ: AtomicU64 = AtomicU64::new(0);

type Read = Box<dyn FnOnce() -> Result<(String, Vec<u8>), String> + Send>;

struct Job {
    ctx: Ctx,
    generation: u64,
    unlimited: bool,
    /// Nome para o aviso, caso este item seja recusado.
    label: String,
    read: Read,
}

/// Uma fila só: os arquivos são preparados um de cada vez e entram na ordem escolhida.
fn queue() -> &'static mpsc::Sender<Job> {
    static QUEUE: OnceLock<mpsc::Sender<Job>> = OnceLock::new();
    QUEUE.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<Job>();
        thread::spawn(move || rx.into_iter().for_each(work));
        tx
    })
}

/// Cabe mais este item na mensagem? `Err` é o motivo mostrado para a pessoa.
fn fits(count: usize, total: usize, size: usize) -> Result<(), String> {
    if count >= ATTACH_BATCH_MAX {
        return Err(format!("Só cabem {ATTACH_BATCH_MAX} por mensagem."));
    }
    if total + size > ATTACH_BATCH_BYTES {
        return Err(format!("Passaria de {} MB somados.", ATTACH_BATCH_BYTES / 1024 / 1024));
    }
    Ok(())
}

fn work(job: Job) {
    let count = {
        let t = TRAY.lock().unwrap();
        if t.generation != job.generation {
            return;
        }
        t.items.len()
    };
    // lista cheia: nem lê o arquivo do disco
    let ready = fits(count, 0, 0).and_then(|()| (job.read)()).and_then(|(name, bytes)| prepare(&name, bytes, job.unlimited));
    let preview = ready.as_ref().ok().and_then(|(_, b)| image_mime(b).and_then(|_| thumbnail(b, 96, 96)));
    let left_out = {
        let mut t = TRAY.lock().unwrap();
        if t.generation != job.generation {
            return;
        }
        let total = t.items.iter().map(|p| p.bytes.len()).sum();
        match ready.and_then(|(name, bytes)| fits(t.items.len(), total, bytes.len()).map(|()| (name, bytes))) {
            Ok((name, bytes)) => {
                let seq = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
                t.items.push(Pending { seq, name, bytes: Arc::new(bytes), preview });
            }
            Err(why) => t.left_out.push(format!("{}: {why}", job.label)),
        }
        t.working -= 1;
        if t.working == 0 {
            std::mem::take(&mut t.left_out)
        } else {
            Vec::new()
        }
    };
    job.ctx.push_pending(true);
    if !left_out.is_empty() {
        job.ctx.toast(false, left_out_text(&left_out));
    }
}

/// "nome: motivo" -> aviso. Com um só, a frase é direta.
fn left_out_text(list: &[String]) -> String {
    const SHOWN: usize = 5;
    let mut text = String::from(if list.len() == 1 { "Ficou de fora — " } else { "Ficaram de fora:\n" });
    text.push_str(&list.iter().take(SHOWN).cloned().collect::<Vec<_>>().join("\n"));
    if list.len() > SHOWN {
        text.push_str(&format!("\n…e mais {}.", list.len() - SHOWN));
    }
    text
}

fn rejected_lines(list: &[AttachRejected]) -> Vec<String> {
    list.iter().map(|r| format!("{}: {}", r.name, sentence(&r.reason))).collect()
}

/// Tira todos os anexos escolhidos (cancelou ou trocou de canal).
pub fn clear_pending(ctx: &Ctx) {
    {
        let mut t = TRAY.lock().unwrap();
        t.generation += 1;
        t.items.clear();
        t.left_out.clear();
        t.working = 0;
    }
    let _ = ctx.ui.upgrade_in_event_loop(|w| w.global::<Files>().set_sending(false));
    ctx.push_pending(false);
}

/// Junta mais itens à mensagem. Cada um é (nome para aviso, leitura que entrega nome e bytes).
fn choose(ctx: &Ctx, picked: Vec<(String, Read)>) {
    let (channel, unlimited) = {
        let s = ctx.st.lock().unwrap();
        (s.cur_channel, s.perms.contains("ignore_limits"))
    };
    if channel == 0 || picked.is_empty() {
        return;
    }
    let generation = {
        let mut t = TRAY.lock().unwrap();
        if t.channel != channel {
            *t = Tray { channel, generation: t.generation + 1, ..Default::default() };
        }
        t.working += picked.len();
        t.generation
    };
    ctx.push_pending(false);
    for (label, read) in picked {
        let _ = queue().send(Job { ctx: ctx.clone(), generation, unlimited, label, read });
    }
}

fn read_path(path: &Path) -> Result<(String, Vec<u8>), String> {
    let meta = std::fs::metadata(path).map_err(|_| "Não consegui ler esse arquivo.".to_string())?;
    if meta.is_dir() {
        return Err("Pastas não podem ser enviadas (compacte em ZIP).".into());
    }
    if meta.len() > READ_MAX {
        return Err("Arquivo grande demais.".into());
    }
    let bytes = std::fs::read(path).map_err(|_| "Não consegui ler esse arquivo.".to_string())?;
    Ok((file_name_of(path), bytes))
}

fn file_name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn choose_paths(ctx: &Ctx, paths: Vec<PathBuf>) {
    let picked = paths
        .into_iter()
        .map(|p| {
            let label = file_name_of(&p);
            (label, Box::new(move || read_path(&p)) as Read)
        })
        .collect();
    choose(ctx, picked);
}

/// Ctrl+V: pega os arquivos copiados ou uma imagem da área de transferência. `false` = é texto,
/// e a colagem normal segue.
fn paste(ctx: &Ctx) -> bool {
    let Ok(mut clip) = arboard::Clipboard::new() else { return false };
    if let Ok(files) = clip.get().file_list() {
        if !files.is_empty() {
            choose_paths(ctx, files);
            return true;
        }
    }
    if clip.get_text().is_ok_and(|t| !t.is_empty()) {
        return false;
    }
    let Ok(img) = clip.get_image() else { return false };
    let (w, h, raw) = (img.width as u32, img.height as u32, img.bytes.into_owned());
    let read: Read = Box::new(move || {
        let rgba = image::RgbaImage::from_raw(w, h, raw).ok_or("Não consegui ler a imagem copiada.")?;
        let mut out = Cursor::new(Vec::new());
        rgba.write_to(&mut out, ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok((format!("print-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S")), out.into_inner()))
    });
    choose(ctx, vec![("Imagem colada".into(), read)]);
    true
}

impl Ctx {
    /// Redesenha a prévia. `focus` devolve o cursor à caixa de mensagem (Enter envia).
    fn push_pending(&self, focus: bool) {
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let (items, working) = {
                let t = TRAY.lock().unwrap();
                (t.items.clone(), t.working)
            };
            let f = w.global::<Files>();
            let total: usize = items.iter().map(|p| p.bytes.len()).sum();
            let count = items.len();
            f.set_pending_summary(match count {
                1 => format!("1 anexo · {}", size_text(total as i64)).into(),
                n => format!("{n} anexos · {}", size_text(total as i64)).into(),
            });
            f.set_pending_files(model(
                items
                    .into_iter()
                    .map(|p| PendingFile {
                        id: p.seq.to_string().into(),
                        name: p.name.into(),
                        size: size_text(p.bytes.len() as i64).into(),
                        has_thumb: p.preview.is_some(),
                        thumb: p.preview.map(slint::Image::from_rgba8).unwrap_or_default(),
                    })
                    .collect(),
            ));
            f.set_pending(count > 0);
            f.set_busy(working > 0);
            if focus && count > 0 && working == 0 {
                f.set_focus_tick(f.get_focus_tick() + 1);
            }
        });
    }

    /// Há anexos escolhidos para este canal? Então envia junto com o texto e devolve `true`.
    pub fn send_pending(&self, channel: Id, text: String) -> bool {
        let (items, working) = {
            let t = TRAY.lock().unwrap();
            if t.channel != channel {
                return false;
            }
            (t.items.clone(), t.working)
        };
        if items.is_empty() && working == 0 {
            return false;
        }
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let f = w.global::<Files>();
            if working > 0 || f.get_sending() {
                // ainda preparando ou já enviando: devolve o texto para a caixa
                w.set_compose_text(text.into());
                if working > 0 {
                    c.toast(false, "Espere os anexos ficarem prontos.");
                }
                return;
            }
            f.set_sending(true);
            thread::spawn(move || c.upload(channel, text, items));
        });
        true
    }

    fn upload(&self, channel: Id, text: String, items: Vec<Pending>) {
        let Some(api) = self.api() else { return };
        // um arquivo só usa o envio simples; vários vão numa mensagem só
        let result = if items.len() == 1 {
            api.send_attachment(channel, &items[0].name, &text, &items[0].bytes).map(|m| (Some(m), Vec::new()))
        } else {
            let files: Vec<(&str, &[u8])> = items.iter().map(|p| (p.name.as_str(), p.bytes.as_slice())).collect();
            api.send_attachments(channel, &text, &files).map(|r| (r.message, r.rejected))
        };
        let (message, warning) = match result {
            Ok((message, rejected)) => {
                (message, (!rejected.is_empty()).then(|| left_out_text(&rejected_lines(&rejected))))
            }
            Err(e) => (None, Some(e)),
        };
        if let Some(w) = warning {
            self.toast(false, w);
        }
        let sent = message.is_some();
        if sent {
            // só tira o que foi neste envio (a pessoa pode ter escolhido mais enquanto ia)
            TRAY.lock().unwrap().items.retain(|p| !items.iter().any(|s| s.seq == p.seq));
        }
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            w.global::<Files>().set_sending(false);
            if !sent && w.get_compose_text().is_empty() {
                w.set_compose_text(text.into());
            }
        });
        self.push_pending(false);
        if let Some(m) = message {
            self.on_event(Event::MessageCreate(m));
        }
    }

    /// Baixa em segundo plano as miniaturas que faltam e redesenha o chat quando chegam.
    pub fn want_attachments(&self, msgs: &[Message]) {
        let todo: Vec<Id> = {
            let mut cache = thumbs().lock().unwrap();
            let all: Vec<Attachment> = msgs.iter().flat_map(|m| m.all_attachments()).collect();
            if cache.len() > 150 {
                // as fotos das fixadas também estão em uso: não saem da memória
                let pinned = msgx::pinned_messages();
                let shown: HashSet<Id> =
                    all.iter().map(|a| a.id).chain(pinned.iter().flat_map(|m| m.all_attachments()).map(|a| a.id)).collect();
                cache.retain(|id, _| shown.contains(id));
            }
            let mut loading = LOADING.get_or_init(Default::default).lock().unwrap();
            all.iter()
                .filter(|a| a.image && !a.removed && !cache.contains_key(&a.id) && loading.insert(a.id))
                .map(|a| a.id)
                .collect()
        };
        if todo.is_empty() {
            return;
        }
        let Some(api) = self.api() else { return };
        let c = self.clone();
        thread::spawn(move || {
            // do fim para o começo: as mais novas (que estão na tela) primeiro
            for id in todo.into_iter().rev() {
                let result = api.attachment(id);
                let done = |id| LOADING.get_or_init(Default::default).lock().unwrap().remove(&id);
                match result {
                    Ok(bytes) => {
                        thumbs().lock().unwrap().insert(id, thumbnail(&bytes, 400, 300));
                        done(id);
                        c.push_messages();
                        c.push_pins();
                    }
                    // falha de rede: tenta de novo na próxima vez que o chat for redesenhado
                    Err(_) => {
                        done(id);
                    }
                }
            }
        });
    }
}

// ---------------------------------------------------------------- salvar

/// Janela do Windows "Salvar como" (bloqueia: chamar fora da thread da interface).
pub(crate) fn save_dialog(suggested: &str) -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetSaveFileNameW, OFN_EXPLORER, OFN_NOCHANGEDIR, OFN_OVERWRITEPROMPT, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut buf = [0u16; 1024];
    for (dest, unit) in buf.iter_mut().zip(suggested.encode_utf16().take(1000)) {
        *dest = unit;
    }
    let filter: Vec<u16> = "Todos os arquivos\0*.*\0\0".encode_utf16().collect();
    let title: Vec<u16> = "Salvar como\0".encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR;
    if unsafe { GetSaveFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(std::ffi::OsString::from_wide(&buf[..len]).into())
}

/// Grava o arquivo marcado como "vindo da internet", para o Windows avisar antes de abri-lo.
fn write_download(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    std::fs::write(path, bytes)?;
    mark_downloaded(path);
    Ok(())
}

fn mark_downloaded(path: &Path) {
    let mut mark = path.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    // discos que não são NTFS não aceitam a marca; o arquivo já está salvo
    let _ = std::fs::write(PathBuf::from(mark), "[ZoneTransfer]\r\nZoneId=3\r\n");
}

/// Pergunta onde salvar, baixa com `fetch` e grava.
pub fn save_as(ctx: &Ctx, name: String, fetch: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static) {
    let c = ctx.clone();
    thread::spawn(move || {
        let Some(path) = save_dialog(&safe_name(&name)) else { return };
        let result = fetch().and_then(|b| write_download(&path, &b).map_err(|e| format!("Não consegui salvar: {e}")));
        match result {
            Ok(()) => c.toast(true, format!("Salvo em {}", path.display())),
            Err(e) => c.toast(false, e),
        }
    });
}

/// Nome limpo e que o Windows aceita ("CON.txt" e parecidos são nomes de aparelhos).
fn safe_name(name: &str) -> String {
    let name = clean_file_name(name);
    let stem = name.split('.').next().unwrap_or_default().trim_end().to_ascii_uppercase();
    let numbered = stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.as_bytes()[3].is_ascii_digit();
    if numbered || matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL") {
        format!("_{name}")
    } else {
        name
    }
}

/// Grava em `dir` sem nunca substituir um arquivo que já existe: se o nome estiver ocupado, vira
/// "nome (2).ext". Devolve `true` se precisou trocar o nome.
fn write_unique(dir: &Path, name: &str, bytes: &[u8]) -> std::io::Result<bool> {
    use std::io::Write;
    let name = safe_name(name);
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) => (stem.to_string(), format!(".{ext}")),
        None => (name.clone(), String::new()),
    };
    for n in 1..1000 {
        let path = dir.join(if n == 1 { name.clone() } else { format!("{stem} ({n}){ext}") });
        // `create_new` falha se já existir: não há como apagar nada sem querer
        match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(mut file) => {
                file.write_all(bytes)?;
                drop(file);
                mark_downloaded(&path);
                return Ok(n > 1);
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists || path.is_dir() => continue,
            Err(e) => return Err(e),
        }
    }
    Err(std::io::Error::other("já existem arquivos demais com esse nome"))
}

/// Janela do Windows para escolher uma pasta (bloqueia: chamar fora da thread da interface).
fn folder_dialog() -> Option<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::{Com::CoTaskMemFree, Ole::OleInitialize};
    use windows_sys::Win32::UI::Shell::{
        SHBrowseForFolderW, SHGetPathFromIDListW, BIF_NEWDIALOGSTYLE, BIF_RETURNONLYFSDIRS, BROWSEINFOW,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    let title: Vec<u16> = "Escolha a pasta onde salvar\0".encode_utf16().collect();
    let mut buf = [0u16; 1024];
    unsafe {
        // a janela nova (com "Criar nova pasta") precisa do OLE ligado nesta thread
        OleInitialize(std::ptr::null());
        let mut info: BROWSEINFOW = std::mem::zeroed();
        info.hwndOwner = GetForegroundWindow();
        info.lpszTitle = title.as_ptr();
        info.ulFlags = BIF_RETURNONLYFSDIRS | BIF_NEWDIALOGSTYLE;
        let list = SHBrowseForFolderW(&info);
        if list.is_null() {
            return None;
        }
        let ok = SHGetPathFromIDListW(list, buf.as_mut_ptr()) != 0;
        CoTaskMemFree(list as *const _);
        if !ok {
            return None;
        }
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(std::ffi::OsString::from_wide(&buf[..len]).into())
}

/// Um item do "Baixar selecionados": nome e como buscar os bytes.
pub type Download = (String, Box<dyn FnOnce() -> Result<Vec<u8>, String> + Send>);

/// Pergunta uma pasta só e salva tudo nela, com os nomes originais.
pub fn save_many(ctx: &Ctx, items: Vec<Download>) {
    if items.is_empty() {
        return;
    }
    let c = ctx.clone();
    thread::spawn(move || {
        let Some(dir) = folder_dialog() else { return };
        c.toast(true, format!("Baixando {}…", plural(items.len(), "item", "itens")));
        let (ok, text) = download_into(&dir, items);
        c.toast(ok, text);
    });
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Baixa e grava cada item. Devolve se deu tudo certo e o resumo para a pessoa.
fn download_into(dir: &Path, items: Vec<Download>) -> (bool, String) {
    let (mut saved, mut renamed, mut failed) = (0usize, 0usize, Vec::new());
    for (name, fetch) in items {
        match fetch().and_then(|b| write_unique(dir, &name, &b).map_err(|e| e.to_string())) {
            Ok(changed) => {
                saved += 1;
                renamed += changed as usize;
            }
            Err(e) => failed.push(format!("{name}: {e}")),
        }
    }
    let mut text = format!("{} em {}", plural(saved, "item salvo", "itens salvos"), dir.display());
    if renamed > 0 {
        text.push_str(&format!(
            "\n{} um nome que já existia: salvei com um número no fim, sem apagar nada.",
            plural(renamed, "tinha", "tinham")
        ));
    }
    if !failed.is_empty() {
        text.push_str(&format!("\nNão salvei {}. {}", plural(failed.len(), "item", "itens"), failed[0]));
    }
    (failed.is_empty(), text)
}

// ---------------------------------------------------------------- ampliar

thread_local! {
    static ANIMATION: slint::Timer = slint::Timer::default();
}
static VIEW: AtomicU64 = AtomicU64::new(0);
/// Uma imagem que dá para ampliar: nome, origem (`None` = anexo do chat) e id.
pub type Shot = (String, Option<String>, Id);
/// As imagens que estão no visualizador (as fotos de um álbum) e qual está na tela.
static VIEWING: Mutex<(Vec<Shot>, usize)> = Mutex::new((Vec::new(), 0));

/// Abre uma imagem grande. `source` = `None` para anexo do chat; senão, item da Galeria ou Lixeira.
pub fn open_viewer(ctx: &Ctx, name: String, source: Option<String>, id: Id) {
    open_album(ctx, vec![(name, source, id)], 0);
}

/// Abre um conjunto de imagens na posição `index`; as setas passam para as outras.
fn open_album(ctx: &Ctx, shots: Vec<Shot>, index: usize) {
    if index >= shots.len() {
        return;
    }
    *VIEWING.lock().unwrap() = (shots, index);
    show_current(ctx);
}

/// Tipos que podem ser abertos no programa padrão para conferir antes de enviar (nada que execute).
const PREVIEW_SAFE: [&str; 16] =
    ["txt", "md", "log", "csv", "json", "pdf", "mp3", "wav", "ogg", "mp4", "webm", "mov", "docx", "xlsx", "pptx", "zip"];

fn previewable(name: &str) -> bool {
    let ext = std::path::Path::new(name).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
    PREVIEW_SAFE.contains(&ext.as_str())
}

/// Clique num anexo que ainda não foi enviado: imagem amplia aqui; os outros abrem numa cópia.
fn preview_pending(ctx: &Ctx, seq: u64) {
    let found = TRAY.lock().unwrap().items.iter().find(|p| p.seq == seq).cloned();
    let Some(item) = found else { return };
    if image_mime(&item.bytes).is_some() {
        VIEWING.lock().unwrap().0.clear();
        let view = VIEW.fetch_add(1, Ordering::SeqCst) + 1;
        let animated = if item.bytes.starts_with(b"GIF8") { gif_frames(&item.bytes) } else { None };
        let Some(frames) = animated.or_else(|| thumbnail(&item.bytes, 1600, 1000).map(|p| vec![(p, 0)])) else {
            ctx.toast(false, "Não consegui abrir essa imagem.");
            return;
        };
        let _ = ctx.ui.upgrade_in_event_loop(move |w| {
            ANIMATION.with(|t| t.stop());
            let f = w.global::<Files>();
            f.set_view_name(item.name.into());
            f.set_view_place(Default::default());
            f.set_view_pending(true);
            f.set_view_open(true);
            show_frames(&w, view, frames);
        });
    } else if previewable(&item.name) {
        let dir = std::env::temp_dir().join("Novinho-previa").join(seq.to_string());
        let name = std::path::Path::new(&item.name).file_name().map(|n| n.to_os_string());
        let done = name.and_then(|n| {
            std::fs::create_dir_all(&dir).ok()?;
            let path = dir.join(n);
            std::fs::write(&path, item.bytes.as_slice()).ok()?;
            std::process::Command::new("explorer.exe").arg(&path).spawn().ok()
        });
        if done.is_none() {
            ctx.toast(false, "Não consegui abrir a prévia desse arquivo.");
        }
    } else {
        ctx.toast(false, "Esse tipo de arquivo não tem prévia antes de enviar.");
    }
}

/// Anda `step` imagens (dá a volta no fim).
fn step_viewer(ctx: &Ctx, step: i32) {
    {
        let mut v = VIEWING.lock().unwrap();
        let n = v.0.len() as i32;
        if n < 2 {
            return;
        }
        v.1 = (v.1 as i32 + step).rem_euclid(n) as usize;
    }
    show_current(ctx);
}

/// A imagem na tela e o lugar dela ("2 de 5", vazio se for uma só).
fn current_shot() -> Option<(Shot, String)> {
    let v = VIEWING.lock().unwrap();
    let place = if v.0.len() > 1 { format!("{} de {}", v.1 + 1, v.0.len()) } else { String::new() };
    v.0.get(v.1).cloned().map(|s| (s, place))
}

fn show_current(ctx: &Ctx) {
    let Some(((name, source, id), place)) = current_shot() else { return };
    let Some(api) = ctx.api() else { return };
    let view = VIEW.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = ctx.ui.upgrade_in_event_loop(move |w| {
        ANIMATION.with(|t| t.stop());
        let f = w.global::<Files>();
        f.set_view_name(name.into());
        f.set_view_place(place.into());
        f.set_view_image(Default::default());
        f.set_view_loading(true);
        f.set_view_pending(false);
        f.set_view_open(true);
    });
    let c = ctx.clone();
    thread::spawn(move || {
        let bytes = match &source {
            Some(s) => api.media_bytes(s, id),
            None => api.attachment(id),
        };
        let frames = bytes.and_then(|b| {
            let animated = if b.starts_with(b"GIF8") { gif_frames(&b) } else { None };
            animated
                .or_else(|| thumbnail(&b, 1600, 1000).map(|p| vec![(p, 0)]))
                .ok_or_else(|| "Não consegui abrir essa imagem.".to_string())
        });
        if VIEW.load(Ordering::SeqCst) != view {
            return;
        }
        match frames {
            Ok(frames) => {
                let _ = c.ui.upgrade_in_event_loop(move |w| show_frames(&w, view, frames));
            }
            Err(e) => {
                let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Files>().set_view_open(false));
                c.toast(false, e);
            }
        }
    });
}

/// Mostra a imagem e, se for GIF, anima só enquanto a janela está aberta.
fn show_frames(w: &MainWindow, view: u64, frames: Vec<(Pixels, u32)>) {
    let f = w.global::<Files>();
    f.set_view_image(slint::Image::from_rgba8(frames[0].0.clone()));
    f.set_view_loading(false);
    if frames.len() < 2 {
        return;
    }
    let weak = w.as_weak();
    let images: Vec<(slint::Image, u32)> = frames.into_iter().map(|(p, ms)| (slint::Image::from_rgba8(p), ms)).collect();
    let (mut index, mut waited) = (0usize, 0u32);
    ANIMATION.with(|timer| {
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(20), move || {
            let Some(w) = weak.upgrade() else { return };
            let f = w.global::<Files>();
            if !f.get_view_open() || VIEW.load(Ordering::SeqCst) != view {
                ANIMATION.with(|t| t.stop());
                return;
            }
            waited += 20;
            if waited >= images[index].1 {
                waited = 0;
                index = (index + 1) % images.len();
                f.set_view_image(images[index].0.clone());
            }
        });
    });
}

// ---------------------------------------------------------------- ligações com a tela

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let f = window.global::<Files>();
    {
        let c = ctx.clone();
        f.on_pick(move || {
            let c = c.clone();
            thread::spawn(move || choose_paths(&c, extras::pick_files()));
        });
    }
    {
        let c = ctx.clone();
        f.on_paste(move || paste(&c));
    }
    {
        let c = ctx.clone();
        f.on_cancel(move || clear_pending(&c));
    }
    {
        // tira um só da prévia
        let c = ctx.clone();
        f.on_remove(move |id| {
            let Ok(seq) = id.parse::<u64>() else { return };
            TRAY.lock().unwrap().items.retain(|p| p.seq != seq);
            c.push_pending(true);
        });
    }
    {
        let c = ctx.clone();
        f.on_preview_pending(move |id| {
            let Ok(seq) = id.parse::<u64>() else { return };
            let c = c.clone();
            thread::spawn(move || preview_pending(&c, seq));
        });
    }
    {
        // clique no anexo do chat: imagem amplia, arquivo é salvo
        let c = ctx.clone();
        f.on_open(move |id| {
            let Ok(id) = id.parse::<Id>() else { return };
            // os anexos da mensagem que tem este (no chat ou numa fixada antiga, fora do que está carregado)
            let has = |l: &Vec<Attachment>| l.iter().any(|a| a.id == id);
            let in_chat = c.st.lock().unwrap().messages.iter().map(|m| m.all_attachments()).find(has);
            let found = in_chat.or_else(|| msgx::pinned_messages().iter().map(|m| m.all_attachments()).find(has));
            let Some(list) = found else { return };
            let Some(a) = list.iter().find(|a| a.id == id && !a.removed).cloned() else { return };
            if a.image {
                let photos: Vec<Shot> =
                    list.into_iter().filter(|a| a.image && !a.removed).map(|a| (a.name, None, a.id)).collect();
                let index = photos.iter().position(|s| s.2 == id).unwrap_or(0);
                open_album(&c, photos, index);
            } else if let Some(api) = c.api() {
                save_as(&c, a.name, move || api.attachment(id));
            }
        });
    }
    {
        let c = ctx.clone();
        f.on_view_save(move || {
            let Some(((name, source, id), _)) = current_shot() else { return };
            let Some(api) = c.api() else { return };
            save_as(&c, name, move || match &source {
                Some(s) => api.media_bytes(s, id),
                None => api.attachment(id),
            });
        });
    }
    {
        let c = ctx.clone();
        f.on_view_step(move |step| step_viewer(&c, step));
    }
    // arrastar arquivos para cima do app (só quando o chat está na tela)
    {
        let c = ctx.clone();
        let weak = window.as_weak();
        window.window().on_winit_window_event(move |_, event| {
            let Some(w) = weak.upgrade() else { return EventResult::Propagate };
            // controlando outro PC: o teclado vai para lá
            if crate::remote::window_event(&w, event) {
                return EventResult::PreventDefault;
            }
            // Ctrl+R reinicia o app (fixo; só chega aqui com a janela em foco)
            if crate::shortcuts::is_restart(event) {
                let weak = weak.clone();
                slint::Timer::single_shot(std::time::Duration::ZERO, move || {
                    if let Some(w) = weak.upgrade() {
                        crate::quit::restart(&w);
                    }
                });
                return EventResult::PreventDefault;
            }
            let chat_on_screen = w.get_logged_in()
                && !w.get_current_channel().is_empty()
                && !w.global::<Settings>().get_open()
                && !(w.global::<Call>().get_open() && w.get_in_voice())
                && w.global::<Share>().get_watching().is_empty();
            let files = w.global::<Files>();
            match event {
                WindowEvent::HoveredFile(_) => files.set_dropping(chat_on_screen),
                WindowEvent::HoveredFileCancelled => files.set_dropping(false),
                WindowEvent::DroppedFile(path) => {
                    files.set_dropping(false);
                    if chat_on_screen {
                        // o Windows entrega um arquivo por vez; todos entram na mesma mensagem
                        choose_paths(&c, vec![path.clone()]);
                    }
                }
                _ => {}
            }
            EventResult::Propagate
        });
    }
}

#[cfg(test)]
mod preview_tests {
    #[test]
    fn preview_never_opens_programs() {
        assert!(super::previewable("nota.TXT"));
        assert!(super::previewable("a.pdf"));
        for bad in ["x.exe", "x.bat", "x.pdf.exe", "x.ps1", "x.lnk", "x.docm", "semextensao"] {
            assert!(!super::previewable(bad), "{bad}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use novinho_proto::ATTACH_MAX_UNLIMITED;

    /// Imagem difícil de comprimir (ruído), em PNG.
    fn noisy_png(side: u32, alpha: u8) -> Vec<u8> {
        let mut seed = 12345u32;
        let img = image::RgbaImage::from_fn(side, side, |_, _| {
            seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            let [a, b, c, _] = seed.to_le_bytes();
            image::Rgba([a, b, c, alpha])
        });
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    #[test]
    fn big_images_shrink_to_fit_without_the_permission() {
        let png = noisy_png(1100, 255);
        assert!(png.len() > ATTACH_MAX);
        let (name, small) = prepare("Foto grande.png", png.clone(), false).unwrap();
        assert_eq!(name, "Foto grande.jpg");
        assert!(small.len() <= ATTACH_MAX && image_mime(&small) == Some("image/jpeg"));
        // com a permissão, vai como está
        assert_eq!(prepare("a.png", png.clone(), true).unwrap().1.len(), png.len());
    }

    #[test]
    fn transparent_images_stay_transparent() {
        let (name, small) = prepare("logo.png", noisy_png(900, 128), false).unwrap();
        assert_eq!(name, "logo.png");
        assert!(small.len() <= ATTACH_MAX && decode_safe(&small).unwrap().color().has_alpha());
    }

    #[test]
    fn big_gifs_files_and_programs_are_refused() {
        let mut gif = b"GIF89a".to_vec();
        gif.resize(ATTACH_MAX + 1, 0);
        assert_eq!(prepare("a.gif", gif.clone(), false).unwrap_err(), "GIF maior que 2 MB não pode ser enviado.");
        assert!(prepare("a.gif", gif, true).is_ok());
        assert_eq!(prepare("a.pdf", vec![1; ATTACH_MAX + 1], false).unwrap_err(), "Arquivo maior que 2 MB.");
        assert!(prepare("a.exe", vec![1; 10], false).is_err());
        assert!(prepare("a.exe", vec![1; 10], true).is_ok());
        assert!(prepare("virus.exe", noisy_png(1100, 255), false).is_err());
        assert!(prepare("a.pdf", vec![1; ATTACH_MAX_UNLIMITED + 1], true).is_err());
    }

    #[test]
    fn huge_dimensions_are_not_opened() {
        // PNG válido de 20000 x 1 pixels: acima do lado máximo
        let img = image::RgbaImage::new(20_000, 1);
        let mut out = Cursor::new(Vec::new());
        img.write_to(&mut out, ImageFormat::Png).unwrap();
        assert!(decode_safe(out.get_ref()).is_none());
        assert!(thumbnail(out.get_ref(), 400, 300).is_none());
    }

    #[test]
    fn a_message_takes_ten_files_up_to_100_mb() {
        assert!(fits(9, 0, 1).is_ok());
        assert_eq!(fits(10, 0, 1).unwrap_err(), "Só cabem 10 por mensagem.");
        assert!(fits(1, ATTACH_BATCH_BYTES - 5, 5).is_ok());
        assert_eq!(fits(1, ATTACH_BATCH_BYTES - 5, 6).unwrap_err(), "Passaria de 100 MB somados.");
    }

    #[test]
    fn left_out_files_are_listed_with_the_reason() {
        assert_eq!(left_out_text(&["a.exe: Programa.".into()]), "Ficou de fora — a.exe: Programa.");
        let many: Vec<String> = (1..=7).map(|n| format!("{n}: x")).collect();
        assert_eq!(left_out_text(&many), "Ficaram de fora:\n1: x\n2: x\n3: x\n4: x\n5: x\n…e mais 2.");
    }

    #[test]
    fn downloading_many_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("novinho-baixar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("foto.png"), b"antigo").unwrap();
        let item = |name: &str, data: &'static [u8]| -> Download { (name.into(), Box::new(move || Ok(data.to_vec()))) };
        let (ok, text) = download_into(&dir, vec![item("foto.png", b"um"), item("foto.png", b"dois"), item("CON.txt", b"tres")]);
        assert!(ok, "{text}");
        assert!(text.starts_with("3 itens salvos em ") && text.contains("2 tinham um nome que já existia"), "{text}");
        let read = |n: &str| std::fs::read(dir.join(n)).unwrap();
        assert_eq!(read("foto.png"), b"antigo");
        assert_eq!(read("foto (2).png"), b"um");
        assert_eq!(read("foto (3).png"), b"dois");
        assert_eq!(read("_CON.txt"), b"tres");
        // a marca de "veio da internet" (só em disco NTFS)
        assert!(read("foto (2).png:Zone.Identifier").starts_with(b"[ZoneTransfer]"));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn sizes_read_well() {
        assert_eq!(size_text(500), "500 B");
        assert_eq!(size_text(2048), "2 KB");
        assert_eq!(size_text(1_572_864), "1,5 MB");
    }
}
