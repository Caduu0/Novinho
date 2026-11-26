//! Anexos do chat: escolher (botão, Ctrl+V ou arrastar), comprimir, enviar, mostrar, ampliar e salvar.
//! O app nunca abre um arquivo recebido: só salva onde a pessoa escolher.

use std::{
    collections::{HashMap, HashSet},
    io::Cursor,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::Duration,
};

use image::{codecs::jpeg::JpegEncoder, imageops::FilterType, DynamicImage, ImageFormat};
use novinho_proto::{check_upload, clean_file_name, image_mime, Attachment, Id, Message, ATTACH_MAX};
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

/// Preenche os campos de anexo de uma linha do chat. Só na thread da interface.
pub fn fill_item(item: &mut MessageItem, att: Option<&Attachment>) {
    let Some(a) = att else { return };
    item.has_att = true;
    item.att_id = a.id.to_string().into();
    item.att_image = a.image;
    item.att_removed = a.removed;
    item.att_gif = a.mime == "image/gif";
    item.att_name = a.name.as_str().into();
    item.att_size = size_text(a.size).into();
    // enquanto a miniatura não chega, reserva um espaço
    (item.att_w, item.att_h) = (240.0, 160.0);
    if let Some(Some(p)) = thumbs().lock().unwrap().get(&a.id) {
        (item.att_w, item.att_h) = (p.width() as f32, p.height() as f32);
        item.att_thumb = slint::Image::from_rgba8(p.clone());
        item.att_has_thumb = true;
    }
}

// ---------------------------------------------------------------- escolher e enviar

#[derive(Clone)]
struct Pending {
    channel: Id,
    name: String,
    bytes: Arc<Vec<u8>>,
}

static PENDING: Mutex<Option<Pending>> = Mutex::new(None);
/// Muda a cada escolha ou cancelamento: um preparo antigo que termina depois é descartado.
static CHOICE: AtomicU64 = AtomicU64::new(0);

/// Tira o anexo escolhido (cancelou, enviou ou trocou de canal).
pub fn clear_pending(ctx: &Ctx) {
    CHOICE.fetch_add(1, Ordering::SeqCst);
    *PENDING.lock().unwrap() = None;
    let _ = ctx.ui.upgrade_in_event_loop(|w| {
        let f = w.global::<Files>();
        f.set_pending(false);
        f.set_busy(false);
        f.set_sending(false);
        f.set_pending_has_thumb(false);
        f.set_pending_thumb(Default::default());
    });
}

/// Prepara em segundo plano e mostra a prévia. `read` entrega (nome, bytes).
fn choose(ctx: &Ctx, read: impl FnOnce() -> Result<(String, Vec<u8>), String> + Send + 'static) {
    let (channel, unlimited) = {
        let s = ctx.st.lock().unwrap();
        (s.cur_channel, s.perms.contains("ignore_limits"))
    };
    if channel == 0 {
        return;
    }
    let choice = CHOICE.fetch_add(1, Ordering::SeqCst) + 1;
    *PENDING.lock().unwrap() = None;
    let _ = ctx.ui.upgrade_in_event_loop(|w| {
        let f = w.global::<Files>();
        f.set_pending(false);
        f.set_busy(true);
    });
    let c = ctx.clone();
    thread::spawn(move || {
        let ready = read().and_then(|(name, bytes)| prepare(&name, bytes, unlimited));
        let preview = ready.as_ref().ok().and_then(|(_, b)| image_mime(b).and_then(|_| thumbnail(b, 96, 96)));
        if CHOICE.load(Ordering::SeqCst) != choice || c.st.lock().unwrap().cur_channel != channel {
            return;
        }
        match ready {
            Ok((name, bytes)) => {
                let (shown, size) = (name.clone(), size_text(bytes.len() as i64));
                *PENDING.lock().unwrap() = Some(Pending { channel, name, bytes: Arc::new(bytes) });
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let f = w.global::<Files>();
                    f.set_pending_name(shown.into());
                    f.set_pending_size(size.into());
                    f.set_pending_has_thumb(preview.is_some());
                    f.set_pending_thumb(preview.map(slint::Image::from_rgba8).unwrap_or_default());
                    f.set_busy(false);
                    f.set_pending(true);
                    f.set_focus_tick(f.get_focus_tick() + 1);
                });
            }
            Err(e) => {
                let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Files>().set_busy(false));
                c.toast(false, e);
            }
        }
    });
}

fn choose_path(ctx: &Ctx, path: PathBuf) {
    choose(ctx, move || {
        let meta = std::fs::metadata(&path).map_err(|_| "Não consegui ler esse arquivo.".to_string())?;
        if meta.is_dir() {
            return Err("Pastas não podem ser enviadas (compacte em ZIP).".into());
        }
        if meta.len() > READ_MAX {
            return Err("Arquivo grande demais.".into());
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let bytes = std::fs::read(&path).map_err(|_| "Não consegui ler esse arquivo.".to_string())?;
        Ok((name, bytes))
    });
}

/// Ctrl+V: pega um arquivo copiado ou uma imagem da área de transferência. `false` = é texto,
/// e a colagem normal segue.
fn paste(ctx: &Ctx) -> bool {
    let Ok(mut clip) = arboard::Clipboard::new() else { return false };
    if let Ok(files) = clip.get().file_list() {
        if let Some(first) = files.into_iter().next() {
            choose_path(ctx, first);
            return true;
        }
    }
    if clip.get_text().is_ok_and(|t| !t.is_empty()) {
        return false;
    }
    let Ok(img) = clip.get_image() else { return false };
    let (w, h, raw) = (img.width as u32, img.height as u32, img.bytes.into_owned());
    choose(ctx, move || {
        let rgba = image::RgbaImage::from_raw(w, h, raw).ok_or("Não consegui ler a imagem copiada.")?;
        let mut out = Cursor::new(Vec::new());
        rgba.write_to(&mut out, ImageFormat::Png).map_err(|e| e.to_string())?;
        Ok((format!("print-{}.png", chrono::Local::now().format("%Y%m%d-%H%M%S")), out.into_inner()))
    });
    true
}

impl Ctx {
    /// Há um anexo escolhido para este canal? Então envia junto com o texto e devolve `true`.
    pub fn send_pending(&self, channel: Id, text: String) -> bool {
        let Some(p) = PENDING.lock().unwrap().clone().filter(|p| p.channel == channel) else { return false };
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let f = w.global::<Files>();
            if f.get_sending() {
                // já está enviando: devolve o texto para a caixa
                w.set_compose_text(text.into());
                return;
            }
            f.set_sending(true);
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.send_attachment(channel, &p.name, &text, &p.bytes) {
                    Ok(m) => {
                        // só limpa se ainda for o mesmo anexo (a pessoa pode ter escolhido outro)
                        let same = PENDING.lock().unwrap().as_ref().is_some_and(|q| Arc::ptr_eq(&q.bytes, &p.bytes));
                        if same {
                            clear_pending(&c);
                        }
                        c.on_event(Event::MessageCreate(m));
                    }
                    Err(e) => {
                        c.toast(false, e);
                        let _ = c.ui.upgrade_in_event_loop(move |w| {
                            w.global::<Files>().set_sending(false);
                            if w.get_compose_text().is_empty() {
                                w.set_compose_text(text.into());
                            }
                        });
                    }
                }
            });
        });
        true
    }

    /// Baixa em segundo plano as miniaturas que faltam e redesenha o chat quando chegam.
    pub fn want_attachments(&self, msgs: &[Message]) {
        let todo: Vec<Id> = {
            let mut cache = thumbs().lock().unwrap();
            if cache.len() > 150 {
                let shown: HashSet<Id> = msgs.iter().filter_map(|m| m.attachment.as_ref().map(|a| a.id)).collect();
                cache.retain(|id, _| shown.contains(id));
            }
            let mut loading = LOADING.get_or_init(Default::default).lock().unwrap();
            msgs.iter()
                .filter_map(|m| m.attachment.as_ref())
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
fn save_dialog(suggested: &str) -> Option<PathBuf> {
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
    let mut mark = path.as_os_str().to_owned();
    mark.push(":Zone.Identifier");
    // discos que não são NTFS não aceitam a marca; o arquivo já está salvo
    let _ = std::fs::write(PathBuf::from(mark), "[ZoneTransfer]\r\nZoneId=3\r\n");
    Ok(())
}

/// Pergunta onde salvar, baixa com `fetch` e grava.
pub fn save_as(ctx: &Ctx, name: String, fetch: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static) {
    let c = ctx.clone();
    thread::spawn(move || {
        let Some(path) = save_dialog(&clean_file_name(&name)) else { return };
        let result = fetch().and_then(|b| write_download(&path, &b).map_err(|e| format!("Não consegui salvar: {e}")));
        match result {
            Ok(()) => c.toast(true, format!("Salvo em {}", path.display())),
            Err(e) => c.toast(false, e),
        }
    });
}

// ---------------------------------------------------------------- ampliar

thread_local! {
    static ANIMATION: slint::Timer = slint::Timer::default();
}
static VIEW: AtomicU64 = AtomicU64::new(0);
/// Como baixar de novo o que está ampliado (para o botão Salvar): (nome, origem, id).
static VIEWING: Mutex<Option<(String, Option<String>, Id)>> = Mutex::new(None);

/// Abre uma imagem grande. `source` = `None` para anexo do chat; senão, item da Galeria ou Lixeira.
pub fn open_viewer(ctx: &Ctx, name: String, source: Option<String>, id: Id) {
    let Some(api) = ctx.api() else { return };
    let view = VIEW.fetch_add(1, Ordering::SeqCst) + 1;
    *VIEWING.lock().unwrap() = Some((name.clone(), source.clone(), id));
    let _ = ctx.ui.upgrade_in_event_loop(move |w| {
        ANIMATION.with(|t| t.stop());
        let f = w.global::<Files>();
        f.set_view_name(name.into());
        f.set_view_image(Default::default());
        f.set_view_loading(true);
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
            thread::spawn(move || {
                if let Some(path) = extras::pick_any_file() {
                    choose_path(&c, path);
                }
            });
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
        // clique no anexo do chat: imagem amplia, arquivo é salvo
        let c = ctx.clone();
        f.on_open(move |id| {
            let Ok(id) = id.parse::<Id>() else { return };
            let found = c.st.lock().unwrap().messages.iter().filter_map(|m| m.attachment.clone()).find(|a| a.id == id);
            let Some(a) = found.filter(|a| !a.removed) else { return };
            if a.image {
                open_viewer(&c, a.name, None, id);
            } else if let Some(api) = c.api() {
                save_as(&c, a.name, move || api.attachment(id));
            }
        });
    }
    {
        let c = ctx.clone();
        f.on_view_save(move || {
            let Some((name, source, id)) = VIEWING.lock().unwrap().clone() else { return };
            let Some(api) = c.api() else { return };
            save_as(&c, name, move || match &source {
                Some(s) => api.media_bytes(s, id),
                None => api.attachment(id),
            });
        });
    }
    // arrastar um arquivo para cima do app (só quando o chat está na tela)
    {
        let c = ctx.clone();
        let weak = window.as_weak();
        window.window().on_winit_window_event(move |_, event| {
            let Some(w) = weak.upgrade() else { return EventResult::Propagate };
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
                        choose_path(&c, path.clone());
                    }
                }
                _ => {}
            }
            EventResult::Propagate
        });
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
    fn sizes_read_well() {
        assert_eq!(size_text(500), "500 B");
        assert_eq!(size_text(2048), "2 KB");
        assert_eq!(size_text(1_572_864), "1,5 MB");
    }
}
