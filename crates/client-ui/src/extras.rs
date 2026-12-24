//! Recursos novos do app: foto/banner de perfil, atalhos globais, teste de microfone, menções com @
//! e permissões de acesso a canais.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        Arc, Mutex, OnceLock,
    },
    thread,
    time::Duration,
};

use novinho_client_core::{
    prefs::save_prefs,
    view::initials,
};
use novinho_client_voice::{keys, mic_test::MicTest as MicLoop, sound::Sound, VoiceCmd};
use novinho_proto::{AccessRef, Id};
use slint::{ComponentHandle, Model};

use super::*;

// ---------------------------------------------------------------- imagens (foto e banner)

pub struct Decoded {
    w: u32,
    h: u32,
    rgba: Vec<u8>,
    /// GIF animado: quadros (RGBA, mesmo tamanho) e quanto tempo cada um fica na tela (ms).
    frames: Vec<Vec<u8>>,
    delays: Vec<u32>,
}

/// ('a' foto | 'b' banner, id do usuário) -> imagem (`None` = a pessoa não tem).
static CACHE: OnceLock<Mutex<HashMap<(char, Id), Option<Arc<Decoded>>>>> = OnceLock::new();
static PENDING: OnceLock<Mutex<HashSet<(char, Id)>>> = OnceLock::new();

fn cache() -> &'static Mutex<HashMap<(char, Id), Option<Arc<Decoded>>>> {
    CACHE.get_or_init(Default::default)
}
fn pending() -> &'static Mutex<HashSet<(char, Id)>> {
    PENDING.get_or_init(Default::default)
}

fn decode(bytes: &[u8], target_w: u32) -> Option<Decoded> {
    if bytes.starts_with(b"GIF8") {
        if let Some(d) = decode_gif(bytes, target_w) {
            return Some(d);
        }
    }
    let img = image::load_from_memory(bytes).ok()?.to_rgba8();
    let (w, h) = img.dimensions();
    Some(Decoded { w, h, rgba: img.into_raw(), frames: Vec::new(), delays: Vec::new() })
}

/// GIF: reduz os quadros (o banner é pequeno na tela) e limita a quantidade para poupar memória.
fn decode_gif(bytes: &[u8], target_w: u32) -> Option<Decoded> {
    use image::{codecs::gif::GifDecoder, imageops::FilterType, AnimationDecoder, DynamicImage, RgbaImage};
    const MAX_FRAMES: usize = 48;
    let max_w = target_w;
    let dec = GifDecoder::new(std::io::Cursor::new(bytes)).ok()?;
    let all: Vec<image::Frame> = dec.into_frames().collect::<Result<_, _>>().ok()?;
    if all.is_empty() {
        return None;
    }
    // se tiver quadros demais, pula alguns somando o tempo deles ao quadro mantido
    let step = all.len().div_ceil(MAX_FRAMES);
    let mut frames = Vec::new();
    let mut delays = Vec::new();
    let (mut w, mut h) = (0, 0);
    for chunk in all.chunks(step) {
        let ms: u32 = chunk
            .iter()
            .map(|f| {
                let (n, d) = f.delay().numer_denom_ms();
                (n / d.max(1)).max(20)
            })
            .sum();
        let buf: &RgbaImage = chunk[0].buffer();
        let (bw, bh) = buf.dimensions();
        let tw = bw.min(max_w);
        let th = ((bh as u64 * tw as u64) / bw.max(1) as u64).max(1) as u32;
        let small = DynamicImage::ImageRgba8(buf.clone()).resize_exact(tw, th, FilterType::Triangle).to_rgba8();
        (w, h) = small.dimensions();
        frames.push(small.into_raw());
        delays.push(ms);
    }
    Some(Decoded { w, h, rgba: frames[0].clone(), frames, delays })
}

/// Quadros de um GIF animado (largura, altura, RGBA de cada quadro, tempo de cada um em ms); `None` se não for animado.
pub(crate) fn gif_anim(bytes: &[u8], max_w: u32) -> Option<(u32, u32, Vec<Vec<u8>>, Vec<u32>)> {
    if !bytes.starts_with(b"GIF8") {
        return None;
    }
    let d = decode_gif(bytes, max_w)?;
    if d.frames.len() < 2 {
        return None;
    }
    Some((d.w, d.h, d.frames, d.delays))
}

thread_local! {
    /// Imagens do Slint já montadas (só vivem na thread da interface): (kind, id) -> (ponteiro, imagem).
    static IMGS: std::cell::RefCell<HashMap<(char, Id), (usize, slint::Image)>> = Default::default();
}

/// Foto (`'a'`) ou banner (`'b'`) de alguém, se já baixada. Só chamar na thread da interface.
pub fn image_of(kind: char, id: Id) -> Option<slint::Image> {
    let d = cache().lock().unwrap().get(&(kind, id)).cloned().flatten()?;
    let ptr = Arc::as_ptr(&d) as usize;
    IMGS.with(|m| {
        let mut m = m.borrow_mut();
        if let Some((p, img)) = m.get(&(kind, id)) {
            if *p == ptr {
                return Some(img.clone());
            }
        }
        let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(d.w, d.h);
        buf.make_mut_bytes().copy_from_slice(&d.rgba);
        let img = slint::Image::from_rgba8(buf);
        m.insert((kind, id), (ptr, img.clone()));
        Some(img)
    })
}

/// (imagem, tem?) pronto para os campos `photo` / `has-photo`.
pub fn photo_of(id: Id) -> (slint::Image, bool) {
    match image_of('a', id) {
        Some(i) => (i, true),
        None => (slint::Image::default(), false),
    }
}

thread_local! {
    /// Quadros de banners animados já montados para o Slint: id -> (ponteiro, imagens).
    static ANIM_IMGS: std::cell::RefCell<HashMap<(char, Id), (usize, Vec<slint::Image>)>> = Default::default();
    static ANIM_START: std::time::Instant = std::time::Instant::now();
}

/// Quadro atual da foto (`'a'`) ou banner (`'b'`) animado de alguém (`None` se não é animado ou não existe).
fn anim_frame(kind: char, id: Id) -> Option<slint::Image> {
    let d = cache().lock().unwrap().get(&(kind, id)).cloned().flatten()?;
    if d.frames.len() < 2 {
        return None;
    }
    let ptr = Arc::as_ptr(&d) as usize;
    let total: u32 = d.delays.iter().sum::<u32>().max(1);
    let mut t = ANIM_START.with(|s| s.elapsed().as_millis() as u32) % total;
    let mut idx = 0;
    for (i, ms) in d.delays.iter().enumerate() {
        if t < *ms {
            idx = i;
            break;
        }
        t -= *ms;
    }
    ANIM_IMGS.with(|m| {
        let mut m = m.borrow_mut();
        let entry = m.entry((kind, id)).or_insert_with(|| (0, Vec::new()));
        if entry.0 != ptr || entry.1.len() != d.frames.len() {
            entry.0 = ptr;
            entry.1 = d
                .frames
                .iter()
                .map(|f| {
                    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(d.w, d.h);
                    buf.make_mut_bytes().copy_from_slice(f);
                    slint::Image::from_rgba8(buf)
                })
                .collect();
        }
        entry.1.get(idx).cloned()
    })
}

/// Id de quem está no cartão de perfil aberto agora.
static PROFILE_ID: Mutex<Id> = Mutex::new(0);

/// Relógio dos GIFs: só mexe na tela enquanto o perfil ou as Configurações estão abertos.
pub fn start_banner_animation(window: &MainWindow, ctx: &Ctx) {
    let w = window.as_weak();
    let c = ctx.clone();
    let timer = Box::leak(Box::new(slint::Timer::default()));
    timer.start(slint::TimerMode::Repeated, Duration::from_millis(70), move || {
        let Some(w) = w.upgrade() else { return };
        let p = w.global::<Profile>();
        if p.get_open() {
            let pid = *PROFILE_ID.lock().unwrap();
            if p.get_has_banner() {
                if let Some(img) = anim_frame('b', pid) {
                    p.set_banner(img);
                }
            }
            if p.get_has_photo() {
                if let Some(img) = anim_frame('a', pid) {
                    p.set_photo(img);
                }
            }
        }
        let s = w.global::<Settings>();
        let me = c.my_id();
        if s.get_open() && s.get_has_banner() {
            if let Some(img) = anim_frame('b', me) {
                s.set_banner(img);
            }
        }
        if w.get_my_has_photo() {
            if let Some(img) = anim_frame('a', me) {
                w.set_my_photo(img.clone());
                if s.get_open() {
                    s.set_photo(img);
                }
            }
        }
        // quadrados da call: foto e banner animados
        let users = w.global::<Call>().get_users();
        let n = users.row_count();
        if n > 0 {
            let ids: HashMap<String, Id> = c.st.lock().unwrap().members.iter().map(|m| (m.user.username.clone(), m.user.id)).collect();
            for i in 0..n {
                let Some(mut row) = users.row_data(i) else { continue };
                let Some(id) = ids.get(row.username.as_str()).copied() else { continue };
                let mut changed = false;
                if row.has_photo {
                    if let Some(img) = anim_frame('a', id) {
                        row.photo = img;
                        changed = true;
                    }
                }
                if row.has_banner {
                    if let Some(img) = anim_frame('b', id) {
                        row.banner = img;
                        changed = true;
                    }
                }
                if changed {
                    users.set_row_data(i, row);
                }
            }
        }
    });
}

/// Descarta as imagens de alguém (mudou a foto/banner).
pub fn forget(id: Id) {
    let mut c = cache().lock().unwrap();
    c.remove(&('a', id));
    c.remove(&('b', id));
}

pub(crate) fn fetch_into_cache(api: &Api, kind: char, id: Id) {
    let what = if kind == 'a' { "avatar" } else { "banner" };
    let img = api.fetch_image(what, id).ok().map(|o| o.and_then(|b| decode(&b, if kind == 'a' { 192 } else { 400 }).map(Arc::new)));
    // erro de rede: não grava (tenta de novo depois); "não tem": grava `None`
    if let Some(img) = img {
        cache().lock().unwrap().insert((kind, id), img);
    }
}

fn is_svg(raw: &[u8]) -> bool {
    let head = String::from_utf8_lossy(&raw[..raw.len().min(4096)]).to_lowercase();
    let head = head.trim_start_matches('\u{feff}').trim_start();
    head.starts_with('<') && head.contains("<svg")
}

/// Abre PNG, JPEG, WebP, GIF (1º quadro) ou SVG. O SVG é desenhado grande, para o zoom não borrar;
/// arquivos e endereços citados dentro dele são ignorados.
pub(crate) fn open_picture(raw: &[u8]) -> Result<image::DynamicImage, String> {
    const SVG_SIDE: f32 = 2048.0;
    if !is_svg(raw) {
        return image::load_from_memory(raw).map_err(|_| "Não consegui abrir essa imagem (use PNG, JPEG, GIF ou SVG).".to_string());
    }
    let draw = || {
        use resvg::{tiny_skia, usvg};
        let mut o = usvg::Options::default();
        o.fontdb_mut().load_system_fonts();
        o.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = usvg::Tree::from_data(raw, &o).ok()?;
        let (w, h) = (tree.size().width(), tree.size().height());
        let k = SVG_SIDE / w.max(h);
        let (pw, ph) = (((w * k).round() as u32).max(1), ((h * k).round() as u32).max(1));
        let mut pm = tiny_skia::Pixmap::new(pw, ph)?;
        resvg::render(&tree, tiny_skia::Transform::from_scale(k, k), &mut pm.as_mut());
        let px = pm.pixels().iter().flat_map(|p| { let c = p.demultiply(); [c.red(), c.green(), c.blue(), c.alpha()] }).collect();
        image::RgbaImage::from_raw(pw, ph, px).map(image::DynamicImage::ImageRgba8)
    };
    draw().ok_or_else(|| "Não consegui ler esse SVG.".to_string())
}

/// Tem alguma parte transparente? (o JPEG a deixaria preta)
pub(crate) fn see_through(img: &image::DynamicImage) -> bool {
    img.color().has_alpha() && img.to_rgba8().pixels().any(|p| p[3] < 255)
}

/// Imagem pronta para a janela de ajuste (no GIF, o primeiro quadro).
pub(crate) fn crop_preview(raw: &[u8]) -> Result<slint::SharedPixelBuffer<slint::Rgba8Pixel>, String> {
    let img = open_picture(raw)?;
    let img = if img.width() > 1100 || img.height() > 1100 { img.thumbnail(1100, 1100) } else { img };
    let rgba = img.to_rgba8();
    Ok(slint::SharedPixelBuffer::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height()))
}

/// Parte da imagem (x, y, largura, altura) na proporção `tw`x`th`. `crop`: (zoom, centro x, centro y)
/// escolhidos na janela de ajuste; sem isso, corta do centro.
pub(crate) fn crop_rect(w: u32, h: u32, tw: u32, th: u32, crop: Option<(f32, f32, f32)>) -> (u32, u32, u32, u32) {
    let (cw, ch) = if (w as u64) * (th as u64) > (h as u64) * (tw as u64) {
        (((h as u64) * (tw as u64) / th as u64) as u32, h)
    } else {
        (w, ((w as u64) * (th as u64) / tw as u64) as u32)
    };
    let (cw, ch) = (cw.clamp(1, w), ch.clamp(1, h));
    let (zoom, ccx, ccy) = crop.map(|(z, x, y)| (z.clamp(1.0, 8.0), x.clamp(0.0, 1.0), y.clamp(0.0, 1.0))).unwrap_or((1.0, 0.5, 0.5));
    let (rw, rh) = (((cw as f32 / zoom) as u32).clamp(1, cw), ((ch as f32 / zoom) as u32).clamp(1, ch));
    let x0 = ((ccx * w as f32 - rw as f32 / 2.0).max(0.0) as u32).min(w - rw);
    let y0 = ((ccy * h as f32 - rh as f32 / 2.0).max(0.0) as u32).min(h - rh);
    (x0, y0, rw, rh)
}

/// Recorta o GIF sem perder a animação. `sizes`: tamanhos de saída, do maior para o menor.
pub(crate) fn crop_gif(raw: &[u8], sizes: &[(u32, u32)], max: usize, crop: Option<(f32, f32, f32)>) -> Result<Vec<u8>, String> {
    let (w, h) = image::ImageReader::with_format(std::io::Cursor::new(raw), image::ImageFormat::Gif)
        .into_dimensions()
        .map_err(|_| "Não consegui abrir esse GIF.".to_string())?;
    if w == 0 || h == 0 {
        return Err("Não consegui abrir esse GIF.".into());
    }
    let (x, y, rw, rh) = crop_rect(w, h, sizes[0].0, sizes[0].1, crop);
    let area = novinho_gifcrop::Area { x: x as f64, y: y as f64, w: rw as f64, h: rh as f64 };
    novinho_gifcrop::crop(raw, area, sizes, max)
}

/// (pode usar GIF na foto e no banner?, tamanho máximo). "Ignorar limites" vale também aqui.
fn gif_rules(c: &Ctx) -> (bool, usize) {
    let s = c.st.lock().unwrap();
    (s.perms.contains("animated_banner"), if s.perms.contains("ignore_limits") { novinho_proto::ATTACH_MAX_UNLIMITED } else { 2 * 1024 * 1024 })
}

const NO_GIF: &str = "Você não tem a permissão \"GIF animado\". Peça a um admin.";

/// Recorta, redimensiona e codifica a imagem escolhida: foto quadrada 256x256, banner 680x272.
/// O GIF continua animado (só com a permissão).
fn prepare(path: &std::path::Path, avatar: bool, can_gif: bool, gif_max: usize, crop: Option<(f32, f32, f32)>) -> Result<Vec<u8>, String> {
    use image::{imageops::FilterType, DynamicImage, ImageFormat};
    let raw = std::fs::read(path).map_err(|_| "Não consegui ler esse arquivo.".to_string())?;
    if raw.starts_with(b"GIF8") {
        if !can_gif {
            return Err(NO_GIF.into());
        }
        let sizes: &[(u32, u32)] = if avatar { &[(256, 256), (192, 192), (128, 128)] } else { &[(680, 272), (510, 204), (400, 160)] };
        return crop_gif(&raw, sizes, gif_max, crop);
    }
    let img = open_picture(&raw)?;
    let (tw, th) = if avatar { (256u32, 256u32) } else { (680, 272) };
    let (x0, y0, rw, rh) = crop_rect(img.width(), img.height(), tw, th, crop);
    let img = img.crop_imm(x0, y0, rw, rh).resize_exact(tw, th, FilterType::Lanczos3);
    let jpeg = |img: &DynamicImage, q: u8| -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, q)
            .encode_image(&DynamicImage::ImageRgb8(img.to_rgb8()))
            .map_err(|e| e.to_string())?;
        Ok(out)
    };
    if avatar {
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).map_err(|e| e.to_string())?;
        let png = png.into_inner();
        if png.len() <= 480 * 1024 {
            return Ok(png);
        }
        return jpeg(&img, 88);
    }
    if see_through(&img) {
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, ImageFormat::Png).map_err(|e| e.to_string())?;
        return Ok(png.into_inner());
    }
    jpeg(&img, 85)
}

#[cfg(test)]
mod picture_tests {
    use super::*;

    #[test]
    fn svg_vira_imagem_grande_e_ignora_arquivos_de_fora() {
        let svg = br##"<?xml version="1.0"?><svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><rect width="20" height="20" fill="#ff0000"/><image href="C:/Windows/Web/Screen/img100.jpg" x="20" width="20" height="20"/></svg>"##;
        let img = open_picture(svg).unwrap();
        assert_eq!((img.width(), img.height()), (2048, 1024));
        let px = img.to_rgba8();
        assert_eq!(px.get_pixel(300, 500).0, [255, 0, 0, 255]);
        assert_eq!(px.get_pixel(1700, 500).0[3], 0);
        assert!(see_through(&img));
        assert!(open_picture(b"<svg quebrado").is_err());
        assert!(open_picture(b"qualquer coisa").is_err());
    }

    #[test]
    fn recorte_segue_o_zoom_e_a_posicao() {
        assert_eq!(crop_rect(1600, 1000, 100, 100, None), (300, 0, 1000, 1000));
        assert_eq!(crop_rect(1600, 1000, 100, 100, Some((2.0, 0.0, 1.0))), (0, 500, 500, 500));
        assert_eq!(crop_rect(3, 1, 300, 100, Some((8.0, 1.0, 1.0))), (2, 0, 1, 1));
    }
}

/// Imagem escolhida e ainda não enviada: caminho, tipo ("avatar", "banner", "user-avatar", "user-banner",
/// "guild-…") e o nome único da pessoa (só nos tipos "user-…").
type CropSrc = (std::path::PathBuf, String, String);
static CROP_SRC: OnceLock<Mutex<Option<CropSrc>>> = OnceLock::new();
fn crop_src() -> &'static Mutex<Option<CropSrc>> {
    CROP_SRC.get_or_init(Default::default)
}

pub(crate) fn set_crop_src(path: std::path::PathBuf, what: &str, user: &str) {
    *crop_src().lock().unwrap() = Some((path, what.to_string(), user.to_string()));
}

/// Escolhe um arquivo e abre a janela de ajuste. `user` = nome único de outra pessoa (tipos "user-…").
fn pick_to_crop(c: &Ctx, what: String, user: String) {
    let c = c.clone();
    let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_busy(true));
    thread::spawn(move || {
        let done = |c: &Ctx| {
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_busy(false));
        };
        let Some(path) = pick_file() else { return done(&c) };
        let raw = std::fs::read(&path).unwrap_or_default();
        if raw.starts_with(b"GIF8") && !gif_rules(&c).0 {
            c.toast(false, NO_GIF);
            return done(&c);
        }
        let buf = match crop_preview(&raw) {
            Ok(b) => b,
            Err(e) => {
                c.toast(false, e);
                return done(&c);
            }
        };
        set_crop_src(path, &what, &user);
        let _ = c.ui.upgrade_in_event_loop(move |w| {
            let s = w.global::<Settings>();
            s.set_crop_img(slint::Image::from_rgba8(buf));
            s.set_crop_what(what.into());
            s.set_msg("".into());
            s.set_crop_open(true);
            s.set_busy(false);
        });
    });
}

/// Administração: troca (Some) ou remove (None) a foto ou o banner de outra pessoa.
fn send_user_image(c: &Ctx, user: &str, what: &str, bytes: Option<&[u8]>) -> Result<(), String> {
    let api = c.api().ok_or("Sem conexão com o servidor.")?;
    api.set_user_image(user, what, bytes)?;
    let id = c.st.lock().unwrap().members.iter().find(|m| m.user.username.eq_ignore_ascii_case(user)).map(|m| m.user.id);
    if let Some(id) = id.or_else(|| admin_ui::card_id_of(user)) {
        c.profile_changed(id);
    }
    Ok(())
}

/// Envia a imagem. A janela de ajuste só fecha se o servidor aceitar.
fn upload_image(c: &Ctx, what: &str, user: &str, bytes: &[u8]) {
    if let Some(what) = what.strip_prefix("user-") {
        return match send_user_image(c, user, what, Some(bytes)) {
            Ok(()) => {
                *crop_src().lock().unwrap() = None;
                c.settings_result(true, if what == "avatar" { "Foto atualizada." } else { "Banner atualizado." });
                let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_crop_open(false));
            }
            Err(e) => c.settings_result(false, e),
        };
    }
    let Some(api) = c.api() else { return };
    match api.set_image(what, Some(bytes)) {
        Ok(()) => {
            *crop_src().lock().unwrap() = None;
            c.settings_result(true, if what == "avatar" { "Foto atualizada." } else { "Banner atualizado." });
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_crop_open(false));
            c.profile_changed(c.my_id());
        }
        Err(e) => c.settings_result(false, e),
    }
}

/// Janela do Windows "Abrir arquivo" (bloqueia: chamar fora da thread da interface).
pub(crate) fn pick_file() -> Option<std::path::PathBuf> {
    open_dialog("Imagens (PNG, JPG, GIF, WebP, SVG)\0*.png;*.jpg;*.jpeg;*.gif;*.webp;*.svg\0Todos os arquivos\0*.*\0\0", "Escolha uma imagem\0")
}

pub(crate) fn pick_sound() -> Option<std::path::PathBuf> {
    open_dialog("Som (.wav)\0*.wav\0\0", "Escolha um som curto\0")
}

/// O .zip de um backup do Novinho.
pub(crate) fn pick_backup() -> Option<std::path::PathBuf> {
    open_dialog("Backup do Novinho (.zip)\0*.zip\0\0", "Escolha o backup\0")
}

/// Para anexar: qualquer tipo, e dá para marcar vários de uma vez. Vazio = cancelou.
pub(crate) fn pick_files() -> Vec<std::path::PathBuf> {
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_ALLOWMULTISELECT, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST,
        OPENFILENAMEW,
    };
    // cabem os nomes de muitos arquivos
    let mut buf = vec![0u16; 64 * 1024];
    let filter: Vec<u16> = "Todos os arquivos\0*.*\0\0".encode_utf16().collect();
    let title: Vec<u16> = "Anexar arquivos (até 10)\0".encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_ALLOWMULTISELECT | OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return Vec::new();
    }
    picked_paths(&buf)
}

/// Resposta da janela com vários: um só vem como caminho completo; vários vêm como
/// "pasta\0nome\0nome\0\0".
fn picked_paths(buf: &[u16]) -> Vec<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let parts: Vec<std::path::PathBuf> = buf
        .split(|&c| c == 0)
        .take_while(|p| !p.is_empty())
        .map(|p| std::ffi::OsString::from_wide(p).into())
        .collect();
    match parts.split_first() {
        Some((dir, names)) if !names.is_empty() => names.iter().map(|n| dir.join(n)).collect(),
        _ => parts,
    }
}

#[cfg(test)]
mod picked_tests {
    use super::picked_paths;
    use std::path::PathBuf;

    #[test]
    fn one_or_many_files_from_the_dialog() {
        let w = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
        assert_eq!(picked_paths(&w("C:\\a\\um.png\0\0lixo")), [PathBuf::from("C:\\a\\um.png")]);
        assert_eq!(
            picked_paths(&w("C:\\a\0um.png\0dois.pdf\0\0lixo")),
            [PathBuf::from("C:\\a\\um.png"), PathBuf::from("C:\\a\\dois.pdf")]
        );
        assert!(picked_paths(&[0, 0]).is_empty());
    }
}

pub(crate) fn open_dialog(filter: &str, title: &str) -> Option<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_EXPLORER, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    let mut buf = [0u16; 1024];
    let filter: Vec<u16> = filter.encode_utf16().collect();
    let title: Vec<u16> = title.encode_utf16().collect();
    let mut ofn: OPENFILENAMEW = unsafe { std::mem::zeroed() };
    ofn.lStructSize = std::mem::size_of::<OPENFILENAMEW>() as u32;
    ofn.lpstrFilter = filter.as_ptr();
    ofn.lpstrFile = buf.as_mut_ptr();
    ofn.nMaxFile = buf.len() as u32;
    ofn.lpstrTitle = title.as_ptr();
    ofn.Flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_EXPLORER | OFN_NOCHANGEDIR;
    if unsafe { GetOpenFileNameW(&mut ofn) } == 0 {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(std::ffi::OsString::from_wide(&buf[..len]).into())
}

impl Ctx {
    fn my_id(&self) -> Id {
        self.st.lock().unwrap().user.as_ref().map(|u| u.id).unwrap_or(0)
    }

    /// Baixa (em segundo plano) a foto de quem ainda não temos e redesenha as listas quando chegar.
    pub fn want_avatars(&self) {
        let ids: Vec<Id> = {
            let s = self.st.lock().unwrap();
            let mut ids: Vec<Id> = s.members.iter().map(|m| m.user.id).collect();
            if let Some(u) = &s.user {
                ids.push(u.id);
            }
            ids
        };
        let voice_ids: Vec<Id> = self.st.lock().unwrap().voice_states.iter().map(|v| v.user.id).collect();
        let (todo, todo_b): (Vec<Id>, Vec<Id>) = {
            let c = cache().lock().unwrap();
            let mut p = pending().lock().unwrap();
            let a = ids.into_iter().filter(|id| !c.contains_key(&('a', *id)) && p.insert(('a', *id))).collect();
            let b = voice_ids.into_iter().filter(|id| !c.contains_key(&('b', *id)) && p.insert(('b', *id))).collect();
            (a, b)
        };
        if todo.is_empty() && todo_b.is_empty() {
            return;
        }
        let Some(api) = self.api() else { return };
        let me = self.clone();
        thread::spawn(move || {
            for id in &todo {
                fetch_into_cache(&api, 'a', *id);
                pending().lock().unwrap().remove(&('a', *id));
            }
            for id in &todo_b {
                fetch_into_cache(&api, 'b', *id);
                pending().lock().unwrap().remove(&('b', *id));
            }
            me.repaint_people();
        });
    }

    /// Redesenha tudo o que mostra foto de gente.
    pub fn repaint_people(&self) {
        self.push_members();
        self.push_channels();
        self.push_messages();
        self.push_my_images();
    }

    /// Cores de foto/banner escolhidas pelas pessoas (servidor antigo não tem: fica a automática).
    pub fn load_colors(&self) {
        let Some(api) = self.api() else { return };
        if let Ok(list) = api.profile_colors() {
            *COLORS.lock().unwrap() = list;
        }
    }

    /// Minha descrição nas Configurações.
    pub fn load_my_bio(&self) {
        let Some(api) = self.api() else { return };
        let bio = api.get_bio(self.my_id()).unwrap_or_default();
        let _ = self.ui.upgrade_in_event_loop(move |w| w.global::<Settings>().set_bio(bio.into()));
    }

    /// Minha foto (rodapé) e minha foto e banner nas Configurações.
    pub fn push_my_images(&self) {
        let id = self.my_id();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let a = image_of('a', id);
            let b = image_of('b', id);
            let mine = COLORS.lock().unwrap().iter().find(|c| c.user_id == id).cloned().unwrap_or_default();
            let s = w.global::<Settings>();
            s.set_tint(tint_of(id));
            s.set_banner_tint(banner_of(id));
            s.set_avatar_hex(mine.avatar.into());
            s.set_banner_hex(mine.banner.into());
            w.set_my_tint(tint_of(id));
            w.set_my_has_photo(a.is_some());
            w.set_my_photo(a.clone().unwrap_or_default());
            let s = w.global::<Settings>();
            s.set_has_photo(a.is_some());
            s.set_photo(a.unwrap_or_default());
            s.set_has_banner(b.is_some());
            s.set_banner(b.unwrap_or_default());
        });
    }

    /// Alguém trocou foto/banner: esquece o que tinha e baixa de novo.
    pub fn profile_changed(&self, id: Id) {
        forget(id);
        let me = self.clone();
        let mine = id == self.my_id();
        thread::spawn(move || {
            let Some(api) = me.api() else { return };
            fetch_into_cache(&api, 'a', id);
            if mine {
                fetch_into_cache(&api, 'b', id);
            }
            me.load_colors();
            me.refresh_card_images(&api, id);
            if *PROFILE_ID.lock().unwrap() == id {
                let bio = api.get_bio(id).unwrap_or_default();
                let _ = me.ui.upgrade_in_event_loop(move |w| {
                    let p = w.global::<Profile>();
                    if p.get_open() {
                        p.set_bio(bio.into());
                    }
                });
            }
            me.repaint_people();
        });
    }
}

/// Separa a descrição do perfil em texto e endereços.
fn split_bio(bio: &str) -> (String, Vec<String>) {
    let (mut text, mut links) = (String::new(), Vec::new());
    for (part, kind) in split_mentions(bio, &[]) {
        if kind == Seg::Link {
            links.push(part);
        } else {
            text.push_str(&part);
        }
    }
    (text.trim().to_string(), links)
}

#[cfg(test)]
mod bio_tests {
    #[test]
    fn bio_links_are_taken_out_of_the_text() {
        let (text, links) = super::split_bio("oi, veja https://novinho.caduu.com.br");
        assert_eq!(text, "oi, veja");
        assert_eq!(links, vec!["https://novinho.caduu.com.br".to_string()]);
        assert_eq!(super::split_bio("https://a.com").0, "");
    }
}

pub fn wire_profile(window: &MainWindow, ctx: &Ctx) {
    {
        // cor da foto (kind 0) ou do banner (kind 1) sem imagem
        let c = ctx.clone();
        window.global::<Settings>().on_set_color(move |kind, hex| {
            let (c, hex) = (c.clone(), hex.trim().to_lowercase());
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                let id = c.my_id();
                let mut mine = COLORS.lock().unwrap().iter().find(|x| x.user_id == id).cloned().unwrap_or_default();
                if kind == 0 {
                    mine.avatar = hex;
                } else {
                    mine.banner = hex;
                }
                match api.set_profile_colors(&mine.avatar, &mine.banner) {
                    Ok(()) => {
                        c.load_colors();
                        c.repaint_people();
                        c.toast(true, "Cor salva.");
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    {
        let p = window.global::<Profile>();
        p.on_bio_text(|bio| split_bio(&bio).0.into());
        p.on_bio_links(|bio| model(split_bio(&bio).1.into_iter().map(SharedString::from).collect::<Vec<_>>()));
        let c = ctx.clone();
        p.on_copy_link(move |url| {
            let ok = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(url.to_string())).is_ok();
            c.toast(ok, if ok { "Link copiado." } else { "Não consegui copiar o link." });
        });
    }
    // Cartão de perfil: carrega a foto e o banner de quem foi aberto.
    {
        let c = ctx.clone();
        window.global::<Profile>().on_opened(move |username| {
            let Some((id, base, joined, plat)) = c.st.lock().unwrap().members.iter().find(|m| m.user.username == username.as_str()).map(|m| (m.user.id, m.user.role, m.joined_at, if m.online { m.platform.clone() } else { String::new() })) else { return };
            *PROFILE_ID.lock().unwrap() = id;
            if let Some(w) = c.ui.upgrade() {
                let p = w.global::<Profile>();
                p.set_can_dm(c.can_dm(id));
                p.set_since(if joined > 0 { since_text(joined).into() } else { "".into() });
                p.set_platform(plat.into());
                // todos os cargos da pessoa (e a cor do nome pelo cargo mais alto)
                p.set_role_rows(model(role_chip_rows(id, base)));
                p.set_name_color(role_color_for(id, base));
                p.set_tint(tint_of(id));
                p.set_banner_tint(banner_of(id));
                if let Some(i) = image_of('a', id) {
                    p.set_photo(i);
                    p.set_has_photo(true);
                }
                if let Some(i) = image_of('b', id) {
                    p.set_banner(i);
                    p.set_has_banner(true);
                }
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                if !cache().lock().unwrap().contains_key(&('b', id)) {
                    fetch_into_cache(&api, 'b', id);
                }
                let bio = api.get_bio(id).unwrap_or_default();
                let bio_name = username.clone();
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let p = w.global::<Profile>();
                    if p.get_open() && p.get_username().as_str() == bio_name.as_str() {
                        p.set_bio(bio.into());
                    }
                });
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let p = w.global::<Profile>();
                    if p.get_open() && p.get_username().as_str() == username.as_str() {
                        let b = image_of('b', id);
                        p.set_has_banner(b.is_some());
                        p.set_banner(b.unwrap_or_default());
                    }
                });
            });
        });
    }
    // Configurações: salvar a descrição do perfil.
    {
        let c = ctx.clone();
        window.global::<Settings>().on_save_bio(move |text| {
            let text = text.trim().to_string();
            if text.chars().count() > 190 {
                c.toast(false, "A descrição pode ter no máximo 190 caracteres.");
                return;
            }
            let c = c.clone();
            c.settings_task(move |c, api| match api.set_bio(&text) {
                Ok(()) => {
                    let saved = text.clone();
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Settings>().set_bio(saved.into()));
                    c.settings_result(true, "Descrição atualizada.");
                }
                Err(e) => c.settings_result(false, e),
            });
        });
    }
    // Configurações: escolher (com tela de zoom/corte), aplicar e remover foto/banner.
    {
        let c = ctx.clone();
        window.global::<Settings>().on_pick_image(move |what| {
            pick_to_crop(&c, what.to_string(), String::new());
        });
        // Administração > Membros: a foto e o banner de outra pessoa
        let c = ctx.clone();
        window.global::<UserCard>().on_pick_image(move |what| {
            let Some(w) = c.ui.upgrade() else { return };
            let user = w.global::<UserCard>().get_username().to_string();
            pick_to_crop(&c, format!("user-{what}"), user);
        });
        let c = ctx.clone();
        window.global::<UserCard>().on_remove_image(move |what| {
            let Some(w) = c.ui.upgrade() else { return };
            let user = w.global::<UserCard>().get_username().to_string();
            let (what, c) = (what.to_string(), c.clone());
            thread::spawn(move || match send_user_image(&c, &user, &what, None) {
                Ok(()) => c.toast(true, if what == "avatar" { "Foto removida." } else { "Banner removido." }),
                Err(e) => c.toast(false, e),
            });
        });
        let c = ctx.clone();
        window.global::<Settings>().on_crop_apply(move |zoom, cx, cy| {
            let Some((path, what, user)) = crop_src().lock().unwrap().clone() else { return };
            if what.starts_with("guild-") {
                let c = c.clone();
                let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_busy(true));
                thread::spawn(move || {
                    guildimg::upload(&c, what == "guild-banner", &path, Some((zoom, cx, cy)));
                    let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_busy(false));
                });
                return;
            }
            let c = c.clone();
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_busy(true));
            thread::spawn(move || {
                let (can_gif, gif_max) = gif_rules(&c);
                match prepare(&path, what.ends_with("avatar"), can_gif, gif_max, Some((zoom, cx, cy))) {
                    Ok(bytes) => upload_image(&c, &what, &user, &bytes),
                    Err(e) => c.settings_result(false, e),
                }
                let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_busy(false));
            });
        });

        let c = ctx.clone();
        window.global::<Settings>().on_remove_image(move |what| {
            let what = what.to_string();
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.set_image(&what, None) {
                    Ok(()) => {
                        c.toast(true, if what == "avatar" { "Foto removida." } else { "Banner removido." });
                        c.profile_changed(c.my_id());
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
}

// ---------------------------------------------------------------- menções com @

fn is_name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '-'
}

/// Primeiro link `http://` ou `https://` do texto (sem pontuação colada no fim).
pub fn first_url(text: &str) -> Option<String> {
    let lower = text.to_ascii_lowercase();
    let start = ["https://", "http://"].iter().filter_map(|p| lower.find(p)).min()?;
    let raw = text.get(start..)?.split_whitespace().next()?;
    let url = raw.trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '"', '\'']);
    (url.len() > "https://".len()).then(|| url.to_string())
}

/// Abre o endereço no navegador padrão (só http/https).
pub fn open_url(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") {
        let _ = std::process::Command::new("rundll32").args(["url.dll,FileProtocolHandler", url]).spawn();
    }
}

/// O nome acaba aqui? Ponto ou traço no fim da frase não faz parte dele.
fn name_ends(rest: &str) -> bool {
    rest.trim_start_matches(['.', '-']).chars().next().is_none_or(|c| !is_name_char(c))
}

/// O texto cita `@username` (com limite de palavra, sem diferenciar maiúsculas)?
pub fn mentions(text: &str, username: &str) -> bool {
    let lower = text.to_lowercase();
    let want = format!("@{}", username.to_lowercase());
    let mut from = 0;
    while let Some(i) = lower[from..].find(&want) {
        let start = from + i;
        let end = start + want.len();
        let before_ok = lower[..start].chars().next_back().is_none_or(|c| !is_name_char(c));
        if before_ok && name_ends(&lower[end..]) {
            return true;
        }
        from = start + 1;
        while !lower.is_char_boundary(from) {
            from += 1;
        }
    }
    false
}

/// Nome especial que marca todo mundo.
pub const EVERYONE: &str = "Todos";

/// Me marcaram (`@meu-usuario` ou `@Todos`)? A própria mensagem também conta.
pub fn mentions_me(text: &str, username: &str) -> bool {
    mentions(text, username) || mentions(text, EVERYONE)
}

/// Qualquer grafia de `@todos` (`@TODOS`, `@todos`) vira `@Todos`.
pub fn normalize_everyone(text: &str) -> String {
    // só ASCII: mantém cada letra no mesmo lugar do texto original
    let lower = text.to_ascii_lowercase();
    let want = format!("@{}", EVERYONE.to_ascii_lowercase());
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    while let Some(i) = lower[from..].find(&want) {
        let start = from + i;
        let end = start + want.len();
        let before_ok = lower[..start].chars().next_back().is_none_or(|c| !is_name_char(c));
        out.push_str(&text[from..start]);
        if before_ok && name_ends(&lower[end..]) {
            out.push('@');
            out.push_str(EVERYONE);
        } else {
            out.push_str(&text[start..end]);
        }
        from = end;
    }
    out.push_str(&text[from..]);
    out
}

/// Tipo de cada pedaço de uma mensagem.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Seg {
    Text,
    Mention,
    Link,
}

/// Quebra o texto em pedaços: texto comum, menção ou link. Só vira menção `@Todos` ou `@usuário` que exista.
/// Serve também para destacar cargos no futuro: basta passar o nome do cargo em `known`.
pub fn split_mentions(text: &str, known: &[String]) -> Vec<(String, Seg)> {
    let mut out: Vec<(String, Seg)> = Vec::new();
    let mut plain = String::new();
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        let c = rest.chars().next().unwrap();
        // o link vem antes: um @nome dentro do endereço não é menção
        if matches!(c, 'h' | 'H') {
            let word = rest.split_whitespace().next().unwrap_or_default();
            if let Some(url) = first_url(word).filter(|u| word.starts_with(u.as_str())) {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), Seg::Text));
                }
                i += url.len();
                out.push((url, Seg::Link));
                continue;
            }
        }
        if c == '@' && text[..i].chars().next_back().is_none_or(|p| !is_name_char(p)) {
            // nome com espaço ou símbolo (cargo "Time de Vendas"): não é uma palavra só
            let long = known
                .iter()
                .filter(|k| !k.chars().all(is_name_char))
                .filter(|k| rest.get(1..1 + k.len()).is_some_and(|s| s.to_lowercase() == k.to_lowercase()) && name_ends(&rest[1 + k.len()..]))
                .max_by_key(|k| k.len());
            if let Some(k) = long {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), Seg::Text));
                }
                out.push((rest[..1 + k.len()].to_string(), Seg::Mention));
                i += 1 + k.len();
                continue;
            }
            let word: String = rest[1..].chars().take_while(|c| is_name_char(*c)).collect();
            // um ponto/traço no fim da frase não faz parte do nome
            let trimmed = word.trim_end_matches(['.', '-']);
            let hit = !trimmed.is_empty() && (trimmed.eq_ignore_ascii_case(EVERYONE) || known.iter().any(|k| k.eq_ignore_ascii_case(trimmed)));
            if hit {
                if !plain.is_empty() {
                    out.push((std::mem::take(&mut plain), Seg::Text));
                }
                out.push((format!("@{}", &rest[1..1 + trimmed.len()]), Seg::Mention));
                i += 1 + trimmed.len();
                continue;
            }
        }
        plain.push(c);
        i += c.len_utf8();
    }
    if !plain.is_empty() {
        out.push((plain, Seg::Text));
    }
    out
}

/// Uma menção destacada é de uma pessoa (tem perfil para abrir) quando não é `@todos`: só viram
/// menção os nomes de usuário que existem e o `@todos` (cargos não viram pedaço clicável).
pub fn is_person_mention(label: &str) -> bool {
    label.strip_prefix('@').is_some_and(|n| !n.eq_ignore_ascii_case(EVERYONE))
}

/// Palavra `@fulano` sendo digitada no fim do texto: devolve (posição do @, o que vem depois).
fn open_mention(text: &str) -> Option<(usize, String)> {
    let at = text.rfind('@')?;
    let before_ok = text[..at].chars().next_back().is_none_or(|c| c.is_whitespace());
    let rest = &text[at + 1..];
    if before_ok && rest.chars().all(is_name_char) {
        Some((at, rest.to_lowercase()))
    } else {
        None
    }
}

pub fn wire_compose(window: &MainWindow, ctx: &Ctx) {
    let c = ctx.clone();
    window.global::<Compose>().on_text_changed(move |text| {
        let q = open_mention(text.as_str()).map(|(_, q)| q);
        let found: Vec<(String, String, Id)> = match q.clone() {
            None => Vec::new(),
            Some(q) => {
                let s = c.st.lock().unwrap();
                let mut v: Vec<&MemberInfo> = s
                    .members
                    .iter()
                    .filter(|m| m.user.username.to_lowercase().starts_with(&q) || m.user.display_name.to_lowercase().starts_with(&q) || (q.len() > 1 && m.user.username.to_lowercase().contains(&q)))
                    .collect();
                v.sort_by_key(|m| (!m.user.username.to_lowercase().starts_with(&q), !m.online));
                v.into_iter().take(6).map(|m| (m.user.username.clone(), m.user.display_name.clone(), m.user.id)).collect()
            }
        };
        let everyone = q.as_deref().is_some_and(|q| EVERYONE.to_lowercase().starts_with(q));
        let Some(w) = c.ui.upgrade() else { return };
        let mut opts: Vec<MentionOpt> = found
            .into_iter()
            .map(|(username, name, id)| {
                let (photo, has_photo) = photo_of(id);
                MentionOpt { username: username.into(), initials: initials(&name).into(), name: name.into(), tint: tint_of(id), photo, has_photo }
            })
            .collect();
        // cargos liberados para menção: depois das pessoas (o nome do cargo entra no texto como @Cargo)
        if let Some(q) = open_mention(text.as_str()).map(|(_, q)| q) {
            let roles: Vec<RoleDef> = ALL_ROLES
                .lock()
                .unwrap()
                .iter()
                .filter(|r| r.mentionable && r.name.to_lowercase().replace(' ', "").starts_with(&q))
                .take(3)
                .cloned()
                .collect();
            for r in roles {
                opts.push(MentionOpt {
                    username: r.name.clone().into(),
                    initials: "@".into(),
                    name: format!("Cargo · {}", r.name).into(),
                    tint: parse_hex(&r.color).unwrap_or_else(|| rgb(0x5865f2)),
                    photo: Default::default(),
                    has_photo: false,
                });
            }
        }
        if everyone {
            opts.insert(0, MentionOpt { username: EVERYONE.into(), name: "Todos (avisa todo mundo)".into(), initials: "@".into(), tint: rgb(0x5865f2), photo: Default::default(), has_photo: false });
        }
        opts.truncate(6);
        w.global::<Compose>().set_suggestions(model(opts));
    });
    window.global::<Compose>().on_pick(|text, username| {
        let t = text.as_str();
        match open_mention(t) {
            Some((at, _)) => format!("{}@{} ", &t[..at], username).into(),
            None => text,
        }
    });
}

// ---------------------------------------------------------------- teste de microfone

static MIC_LOOP: Mutex<Option<MicLoop>> = Mutex::new(None);
static MIC_GEN: AtomicU64 = AtomicU64::new(0);

/// Para o teste (se estiver rodando) e devolve a call ao normal.
pub fn stop_mic_test(c: &Ctx) {
    MIC_GEN.fetch_add(1, Ordering::SeqCst);
    if let Some(t) = MIC_LOOP.lock().unwrap().take() {
        t.stop();
        c.voice_send(VoiceCmd::SetMicTest(false));
    }
    let _ = c.ui.upgrade_in_event_loop(|w| {
        let m = w.global::<MicTest>();
        m.set_active(false);
        m.set_level(0);
    });
}

pub fn wire_mic_test(window: &MainWindow, ctx: &Ctx) {
    let c = ctx.clone();
    window.global::<MicTest>().on_toggle(move || {
        if MIC_LOOP.lock().unwrap().is_some() {
            stop_mic_test(&c);
            return;
        }
        let (mic, speaker) = {
            let p = c.prefs.lock().unwrap();
            (p.mic.clone(), p.speaker.clone())
        };
        let c = c.clone();
        thread::spawn(move || match MicLoop::start(&mic, &speaker) {
            Ok(t) => {
                *MIC_LOOP.lock().unwrap() = Some(t);
                // ninguém na call me ouve e eu não ouço a call enquanto testo
                c.voice_send(VoiceCmd::SetMicTest(true));
                let gen = MIC_GEN.fetch_add(1, Ordering::SeqCst) + 1;
                let _ = c.ui.upgrade_in_event_loop(|w| w.global::<MicTest>().set_active(true));
                while MIC_GEN.load(Ordering::SeqCst) == gen {
                    let level = MIC_LOOP.lock().unwrap().as_ref().map(|t| t.level()).unwrap_or(0) as i32;
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<MicTest>().set_level(level));
                    thread::sleep(Duration::from_millis(70));
                }
            }
            Err(e) => c.toast(false, format!("Teste de microfone: {e}")),
        });
    });
}

// ---------------------------------------------------------------- atalhos globais

/// Enquanto o usuário escolhe uma tecla nova, os atalhos ficam parados.
static CAPTURING: AtomicBool = AtomicBool::new(false);

fn hotkey_name(vk: i32) -> String {
    if vk == 0 { "Nenhum".into() } else { keys::chord_name(vk) }
}

pub fn init_hotkey_names(window: &MainWindow, p: &novinho_client_core::prefs::Prefs) {
    let s = window.global::<Settings>();
    s.set_ptt_key_name(hotkey_name(p.ptt_vk).into());
    s.set_key_mic_name(hotkey_name(p.key_mic).into());
    s.set_key_deaf_name(hotkey_name(p.key_deaf).into());
    s.set_key_overlay_name(hotkey_name(p.key_overlay).into());
    s.set_key_leave_name(hotkey_name(p.key_leave).into());
}

pub fn wire_hotkeys(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Settings>();
    {
        let c = ctx.clone();
        s.on_capture_hotkey(move |which| {
            let c = c.clone();
            CAPTURING.store(true, Ordering::SeqCst);
            let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Settings>().set_hk_capturing(which));
            thread::spawn(move || {
                if let Some(vk) = keys::wait_for_chord(Duration::from_secs(8)) {
                    set_hotkey(&c, which, vk);
                }
                CAPTURING.store(false, Ordering::SeqCst);
                let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_hk_capturing(0));
            });
        });
        let c = ctx.clone();
        s.on_clear_hotkey(move |which| set_hotkey(&c, which, 0));
    }
    // vigia as teclas (só acorda rápido se houver algum atalho definido)
    let c = ctx.clone();
    thread::spawn(move || {
        let mut down = [false; 4];
        loop {
            let (keys_now, any) = {
                let p = c.prefs.lock().unwrap();
                ([p.key_mic, p.key_deaf, p.key_overlay, p.key_leave], p.key_mic != 0 || p.key_deaf != 0 || p.key_overlay != 0 || p.key_leave != 0)
            };
            thread::sleep(Duration::from_millis(if any { 25 } else { 300 }));
            if CAPTURING.load(Ordering::SeqCst) {
                continue;
            }
            for (i, vk) in keys_now.iter().enumerate() {
                let d = *vk != 0 && keys::chord_down(*vk);
                if d && !down[i] {
                    match i {
                        0 => {
                            let _ = c.ui.upgrade_in_event_loop(|w| w.invoke_toggle_mic());
                        }
                        1 => {
                            let _ = c.ui.upgrade_in_event_loop(|w| w.invoke_toggle_deaf());
                        }
                        2 => toggle_overlay(&c),
                        // sair da call: só vale se eu estiver numa
                        _ => {
                            let _ = c.ui.upgrade_in_event_loop(|w| {
                                if w.get_in_voice() {
                                    w.invoke_leave_voice();
                                }
                            });
                        }
                    }
                }
                down[i] = d;
            }
        }
    });
}

fn set_hotkey(c: &Ctx, which: i32, vk: i32) {
    {
        let mut p = c.prefs.lock().unwrap();
        match which {
            1 => p.ptt_vk = vk,
            2 => p.key_mic = vk,
            3 => p.key_deaf = vk,
            5 => p.key_leave = vk,
            _ => p.key_overlay = vk,
        }
        save_prefs(&p);
    }
    if which == 1 {
        c.voice_send(novinho_client_voice::VoiceCmd::SetPttKey(vk));
    }
    let name = hotkey_name(vk);
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        let s = w.global::<Settings>();
        match which {
            1 => s.set_ptt_key_name(name.into()),
            2 => s.set_key_mic_name(name.into()),
            3 => s.set_key_deaf_name(name.into()),
            5 => s.set_key_leave_name(name.into()),
            _ => s.set_key_overlay_name(name.into()),
        }
    });
}

fn toggle_overlay(c: &Ctx) {
    let on = {
        let mut p = c.prefs.lock().unwrap();
        p.overlay = !p.overlay;
        save_prefs(&p);
        p.overlay
    };
    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Settings>().set_overlay_on(on));
    c.push_channels();
    c.toast(true, if on { "Overlay ligado." } else { "Overlay desligado." });
}

// ---------------------------------------------------------------- sons

/// Toca um aviso da call: respeita o que a pessoa desligou ou trocou em Configurações > Sons.
pub fn play(s: Sound) {
    style::play_sound(s);
}

// ---------------------------------------------------------------- acesso a canais e categorias

#[derive(Default)]
struct AccessState {
    kind: String,
    target: Id,
    selected: HashSet<(String, Id)>,
    roles: Vec<(Id, String, slint::Color)>,
    users: Vec<(Id, String)>,
    search: String,
}

static ACCESS: Mutex<Option<AccessState>> = Mutex::new(None);

fn access_rows(a: &AccessState) -> (Vec<AccessRow>, Vec<AccessRow>) {
    let q = a.search.to_lowercase();
    let roles = a
        .roles
        .iter()
        .map(|(id, name, tint)| AccessRow { kind: "role".into(), id: id.to_string().into(), name: name.clone().into(), tint: *tint, on: a.selected.contains(&("role".to_string(), *id)), photo: Default::default(), has_photo: false, initials: SharedString::new() })
        .collect();
    let users = a
        .users
        .iter()
        .filter(|(_, n)| q.is_empty() || n.to_lowercase().contains(&q))
        .map(|(id, name)| {
            let (photo, has_photo) = photo_of(*id);
            AccessRow { kind: "user".into(), id: id.to_string().into(), name: name.clone().into(), tint: tint_of(*id), on: a.selected.contains(&("user".to_string(), *id)), photo, has_photo, initials: initials(name).into() }
        })
        .collect();
    (roles, users)
}

fn push_access(c: &Ctx) {
    // as fotos só podem ser montadas na thread da interface
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        let (roles, users) = {
            let g = ACCESS.lock().unwrap();
            match g.as_ref() {
                Some(a) => access_rows(a),
                None => return,
            }
        };
        let a = w.global::<Access>();
        a.set_roles(model(roles));
        a.set_users(model(users));
    });
}

pub fn wire_access(window: &MainWindow, ctx: &Ctx) {
    let a = window.global::<Access>();
    {
        let c = ctx.clone();
        a.on_open_for(move |kind, target, title| {
            let (kind, Ok(target)) = (kind.to_string(), target.parse::<Id>()) else { return };
            let title = title.to_string();
            let c = c.clone();
            let _ = c.ui.upgrade_in_event_loop(move |w| {
                let a = w.global::<Access>();
                a.set_title(title.into());
                a.set_msg("".into());
                a.set_search("".into());
                a.set_roles(model(Vec::new()));
                a.set_users(model(Vec::new()));
                a.set_open(true);
            });
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                let selected = match api.get_access(&kind, target) {
                    Ok(v) => v.into_iter().map(|r| (r.kind, r.id)).collect::<HashSet<_>>(),
                    Err(e) => {
                        let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Access>().set_msg(e.into()));
                        return;
                    }
                };
                let mut roles: Vec<(Id, String, slint::Color)> = api
                    .base_roles()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|r| (r.id, r.name, parse_hex(&r.color).unwrap_or(rgb(0x94a3b8))))
                    .collect();
                roles.sort_by_key(|r| r.0);
                for r in api.list_roles().unwrap_or_default().into_iter().filter(|r| r.base.is_empty()) {
                    roles.push((r.id, r.name, parse_hex(&r.color).unwrap_or(rgb(0x5865f2))));
                }
                let users: Vec<(Id, String)> =
                    c.st.lock().unwrap().members.iter().map(|m| (m.user.id, m.user.display_name.clone())).collect();
                *ACCESS.lock().unwrap() = Some(AccessState { kind, target, selected, roles, users, search: String::new() });
                push_access(&c);
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_toggled(move |kind, id, on| {
            let Ok(id) = id.parse::<Id>() else { return };
            if let Some(st) = ACCESS.lock().unwrap().as_mut() {
                let key = (kind.to_string(), id);
                if on {
                    st.selected.insert(key);
                } else {
                    st.selected.remove(&key);
                }
            }
            let _ = &c;
        });
        let c = ctx.clone();
        a.on_search_changed(move |q| {
            if let Some(st) = ACCESS.lock().unwrap().as_mut() {
                st.search = q.to_string();
            }
            push_access(&c);
        });
    }
    {
        let c = ctx.clone();
        a.on_save(move || {
            let (kind, target, subjects) = {
                let g = ACCESS.lock().unwrap();
                let Some(st) = g.as_ref() else { return };
                let mut s: Vec<AccessRef> = st.selected.iter().map(|(k, i)| AccessRef { kind: k.clone(), id: *i }).collect();
                s.sort_by_key(|r| (r.kind.clone(), r.id));
                (st.kind.clone(), st.target, s)
            };
            let restricted = !subjects.is_empty();
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.set_access(&kind, target, subjects) {
                    Ok(()) => {
                        let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Access>().set_open(false));
                        c.toast(true, if restricted { "Acesso atualizado: agora só quem você marcou entra." } else { "Acesso liberado para todo mundo." });
                    }
                    Err(e) => {
                        let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Access>().set_msg(e.into()));
                    }
                }
            });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn role_names_are_highlighted_even_with_spaces() {
        let known = vec!["GAYS".to_string(), "Time de Vendas".to_string()];
        let v = split_mentions("oi @gays e @Time de Vendas! @Time de Vendasx", &known);
        let marked: Vec<&str> = v.iter().filter(|p| p.1 == Seg::Mention).map(|p| p.0.as_str()).collect();
        assert_eq!(marked, vec!["@gays", "@Time de Vendas"]);
    }

    #[test]
    fn mention_detection() {
        assert!(mentions("oi @caduu tudo bem?", "caduu"));
        assert!(mentions("@Caduu!", "caduu"));
        assert!(!mentions("email@caduu.com", "caduu"));
        assert!(!mentions("oi @caduuzinho", "caduu"));
        assert!(mentions("@x @caduu", "caduu"));
        assert!(!mentions("sem mencao", "caduu"));
    }

    #[test]
    fn everyone_and_self_mentions() {
        assert!(mentions_me("oi @TODOS!", "ana"));
        assert!(mentions_me("oi @ana", "ana"));
        assert!(!mentions_me("oi @todosmundo", "ana"));
        assert_eq!(normalize_everyone("oi @todos e @TODOS, a@todos @todosx"), "oi @Todos e @Todos, a@todos @todosx");
    }

    #[test]
    fn so_mencao_de_pessoa_abre_perfil() {
        assert!(is_person_mention("@Sextape"));
        assert!(!is_person_mention(&format!("@{EVERYONE}")));
        assert!(!is_person_mention("sem arroba"));
    }

    #[test]
    fn mention_at_the_end_of_a_sentence_counts() {
        assert!(mentions_me("bom dia @Todos.", "ana"));
        assert!(mentions_me("valeu @ana...", "ana"));
        assert!(!mentions_me("oi @ana.silva", "ana"));
        assert_eq!(normalize_everyone("fim @todos."), "fim @Todos.");
    }

    #[test]
    fn normalize_survives_letters_that_change_size_in_lowercase() {
        assert_eq!(normalize_everyone("İ @todos é"), "İ @Todos é");
        assert_eq!(normalize_everyone("\u{212A}\u{212A} @TODOS ção"), "\u{212A}\u{212A} @Todos ção");
    }

    #[test]
    fn split_separates_only_the_link() {
        let v = split_mentions("so o @betol @Todos veja https://exemplo.com/pagina.", &[]);
        let want = [("so o @betol ", Seg::Text), ("@Todos", Seg::Mention), (" veja ", Seg::Text), ("https://exemplo.com/pagina", Seg::Link), (".", Seg::Text)];
        assert_eq!(v, want.map(|(t, k)| (t.to_string(), k)));
        // um @nome dentro do endereço é parte do link
        let v = split_mentions("HTTP://x.com/@Todos é isso", &[]);
        assert_eq!(v[0], ("HTTP://x.com/@Todos".to_string(), Seg::Link));
        assert!(v.iter().all(|p| p.1 != Seg::Mention));
        // endereço pela metade é texto comum
        assert_eq!(split_mentions("https:// nada", &[]), vec![("https:// nada".to_string(), Seg::Text)]);
    }

    #[test]
    fn split_marks_only_known_names() {
        let known = vec!["caduu".to_string()];
        let v = split_mentions("ei @Caduu, @todos e @fulano", &known);
        let marked: Vec<&str> = v.iter().filter(|p| p.1 == Seg::Mention).map(|p| p.0.as_str()).collect();
        assert_eq!(marked, vec!["@Caduu", "@todos"]);
        assert_eq!(v.iter().map(|p| p.0.as_str()).collect::<String>(), "ei @Caduu, @todos e @fulano");
    }

    #[test]
    fn open_mention_only_at_the_end() {
        assert_eq!(open_mention("oi @ca"), Some((3, "ca".into())));
        assert_eq!(open_mention("@"), Some((0, String::new())));
        assert_eq!(open_mention("oi @ca tudo"), None);
        assert_eq!(open_mention("a@b"), None);
        assert_eq!(open_mention("sem"), None);
    }
}

// ---------------------------------------------------------------- câmeras

thread_local! {
    /// Último quadro de câmera de cada pessoa (pelo nome de exibição). Só na thread da interface.
    static CAM_IMGS: std::cell::RefCell<HashMap<String, slint::Image>> = Default::default();
}

/// Quadro da câmera de quem tem esse nome de exibição (só na thread da interface).
pub fn cam_of(name: &str) -> Option<slint::Image> {
    CAM_IMGS.with(|m| m.borrow().get(name).cloned())
}

thread_local! {
    /// Prévia da minha própria transmissão de tela (pelo meu nome de exibição). Só na thread da interface.
    static SCREEN_IMGS: std::cell::RefCell<HashMap<String, slint::Image>> = Default::default();
}

pub fn screen_of(name: &str) -> Option<slint::Image> {
    SCREEN_IMGS.with(|m| m.borrow().get(name).cloned())
}

impl Ctx {
    /// Chegaram quadros novos de câmera (ou alguém desligou): atualiza os quadrados da call.
    pub fn apply_cam_frames(&self) {
        let frames = novinho_client_voice::viewer::take_cam_frames();
        let (names, on): (HashMap<String, String>, HashSet<String>) = {
            let s = self.st.lock().unwrap();
            (s.peer_ids.iter().map(|(n, id)| (id.clone(), n.clone())).collect(), s.cams.clone())
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            CAM_IMGS.with(|m| {
                let mut m = m.borrow_mut();
                for (id, f) in frames {
                    let is_screen = id.ends_with("#screen");
                    let base = id.trim_end_matches("#screen");
                    let Some(name) = names.get(base) else { continue };
                    let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(f.width, f.height);
                    buf.make_mut_bytes().copy_from_slice(&f.data);
                    let img = slint::Image::from_rgba8(buf);
                    if is_screen {
                        SCREEN_IMGS.with(|s| s.borrow_mut().insert(name.clone(), img));
                    } else {
                        m.insert(name.clone(), img);
                    }
                }
                m.retain(|n, _| on.contains(n));
            });
            // a prévia da tela só vale enquanto eu transmito
            if !w.global::<Share>().get_sharing() {
                SCREEN_IMGS.with(|s| s.borrow_mut().clear());
            }
            let users = w.global::<Call>().get_users();
            for i in 0..users.row_count() {
                if let Some(mut row) = users.row_data(i) {
                    let cam = cam_of(row.name.as_str());
                    row.has_cam = cam.is_some();
                    row.cam = cam.unwrap_or_default();
                    let scr = screen_of(row.name.as_str());
                    row.has_screen = scr.is_some();
                    row.screen = scr.unwrap_or_default();
                    users.set_row_data(i, row);
                }
            }
            crate::desktop::check_cam_full(&w);
        });
    }
}

/// "12 de setembro de 2026" (para o "No Novinho desde").
pub(crate) fn since_text(ms: i64) -> String {
    use chrono::{Datelike, TimeZone};
    const M: [&str; 12] = ["janeiro", "fevereiro", "março", "abril", "maio", "junho", "julho", "agosto", "setembro", "outubro", "novembro", "dezembro"];
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| format!("{} de {} de {}", t.day(), M[t.month0() as usize], t.year()))
        .unwrap_or_default()
}
