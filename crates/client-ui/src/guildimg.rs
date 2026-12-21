//! Foto e capa do servidor: baixa quando mudam (icon_at / banner_at) e envia as escolhidas no painel.

use std::sync::Mutex;
use std::thread;

use novinho_proto::Id;
use slint::ComponentHandle;

use super::*;

/// (servidor, icon_at, banner_at) da última imagem posta na tela.
static SHOWN: Mutex<(Id, i64, i64)> = Mutex::new((0, -1, -1));

type Buf = slint::SharedPixelBuffer<slint::Rgba8Pixel>;
/// Primeiro quadro + (se for GIF animado) todos os quadros com o tempo de cada um.
struct Loaded {
    first: Buf,
    anim: Option<(Vec<Buf>, Vec<u32>)>,
}

thread_local! {
    /// [foto, capa]: quadros do GIF animado já montados para o Slint e o tempo de cada um.
    static ANIM: std::cell::RefCell<[Option<(Vec<slint::Image>, Vec<u32>)>; 2]> = Default::default();
    static ANIM_START: std::time::Instant = std::time::Instant::now();
}

fn load(bytes: &[u8], max_w: u32) -> Option<Loaded> {
    let first = to_image(bytes, max_w)?;
    let anim = extras::gif_anim(bytes, max_w).map(|(w, h, frames, delays)| {
        let bufs = frames
            .iter()
            .map(|f| {
                let mut b = Buf::new(w, h);
                b.make_mut_bytes().copy_from_slice(f);
                b
            })
            .collect();
        (bufs, delays)
    });
    Some(Loaded { first, anim })
}

fn set_anim(slot: usize, a: Option<(Vec<Buf>, Vec<u32>)>) {
    let v = a.map(|(bufs, d)| (bufs.into_iter().map(slint::Image::from_rgba8).collect::<Vec<_>>(), d));
    ANIM.with(|m| m.borrow_mut()[slot] = v);
}

/// Anda os quadros da foto e da capa do servidor quando são GIF animado.
pub(crate) fn start_animation(window: &MainWindow) {
    let weak = window.as_weak();
    let timer = Box::leak(Box::new(slint::Timer::default()));
    let last = std::cell::Cell::new([usize::MAX; 2]);
    timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(70), move || {
        let Some(w) = weak.upgrade() else { return };
        let ms = ANIM_START.with(|t| t.elapsed().as_millis() as u32);
        for slot in 0..2 {
            let pick = ANIM.with(|m| {
                let m = m.borrow();
                let (imgs, delays) = m[slot].as_ref()?;
                let total: u32 = delays.iter().sum::<u32>().max(1);
                let mut t = ms % total;
                let mut i = 0;
                for (k, d) in delays.iter().enumerate() {
                    if t < *d { i = k; break; }
                    t -= d;
                }
                Some((i, imgs[i].clone()))
            });
            let Some((i, img)) = pick else { continue };
            let mut l = last.get();
            if l[slot] == i { continue }
            l[slot] = i;
            last.set(l);
            let a = w.global::<Admin>();
            if slot == 0 { a.set_guild_icon(img.clone()); w.set_guild_icon(img); } else { a.set_guild_banner(img.clone()); w.set_guild_banner(img); }
        }
    });
}

fn to_image(bytes: &[u8], max_w: u32) -> Option<slint::SharedPixelBuffer<slint::Rgba8Pixel>> {
    let img = image::load_from_memory(bytes).ok()?;
    let img = if img.width() > max_w { img.resize(max_w, max_w * 4, image::imageops::FilterType::Triangle) } else { img };
    let rgba = img.to_rgba8();
    Some(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height()))
}

/// Confere se a foto ou a capa do servidor atual mudou e, se mudou, baixa de novo.
pub(crate) fn refresh(c: &Ctx) {
    let (gid, icon_at, banner_at) = {
        let s = c.st.lock().unwrap();
        let g = s.guilds.iter().find(|g| g.id == s.cur_guild);
        (s.cur_guild, g.map(|g| g.icon_at).unwrap_or(0), g.map(|g| g.banner_at).unwrap_or(0))
    };
    let (want_icon, want_banner) = {
        let mut shown = SHOWN.lock().unwrap();
        let wi = shown.0 != gid || shown.1 != icon_at;
        let wb = shown.0 != gid || shown.2 != banner_at;
        *shown = (gid, icon_at, banner_at);
        (wi, wb)
    };
    if gid == 0 || (!want_icon && !want_banner) {
        return;
    }
    let Some(api) = c.api() else { return };
    let c = c.clone();
    thread::spawn(move || {
        let icon = if want_icon { Some(if icon_at == 0 { None } else { api.guild_image(gid, false).ok().flatten().and_then(|b| load(&b, 256)) }) } else { None };
        let banner = if want_banner { Some(if banner_at == 0 { None } else { api.guild_image(gid, true).ok().flatten().and_then(|b| load(&b, 900)) }) } else { None };
        let _ = c.ui.upgrade_in_event_loop(move |w| {
            let a = w.global::<Admin>();
            if let Some(i) = icon {
                set_anim(0, i.as_ref().and_then(|l| l.anim.clone()));
                let img = i.map(|l| slint::Image::from_rgba8(l.first));
                w.set_has_guild_icon(img.is_some());
                a.set_has_guild_icon(img.is_some());
                a.set_guild_icon(img.clone().unwrap_or_default());
                w.set_guild_icon(img.unwrap_or_default());
            }
            if let Some(b) = banner {
                set_anim(1, b.as_ref().and_then(|l| l.anim.clone()));
                let img = b.map(|l| slint::Image::from_rgba8(l.first));
                w.set_has_guild_banner(img.is_some());
                a.set_has_guild_banner(img.is_some());
                a.set_guild_banner(img.clone().unwrap_or_default());
                w.set_guild_banner(img.unwrap_or_default());
            }
        });
    });
}

/// Esquece o que estava na tela (troca de conta).
pub(crate) fn forget() {
    *SHOWN.lock().unwrap() = (0, -1, -1);
}

/// Recorta do centro na proporção pedida e devolve PNG (foto) ou JPEG (capa).
fn prepare(path: &std::path::Path, banner: bool, crop: Option<(f32, f32, f32)>) -> Result<Vec<u8>, String> {
    use image::{imageops::FilterType, DynamicImage, ImageFormat};
    let raw = std::fs::read(path).map_err(|_| "Não consegui ler esse arquivo.".to_string())?;
    // SVG vai como está: o servidor converte em imagem
    let head = String::from_utf8_lossy(&raw[..raw.len().min(512)]).to_lowercase();
    // GIF animado vai como está: o servidor guarda sem converter
    if raw.starts_with(b"GIF8") {
        return Ok(raw);
    }
    if head.contains("<svg") || (head.contains("<?xml") && head.contains("svg")) {
        return Ok(raw);
    }
    let img = image::load_from_memory(&raw).map_err(|_| "Não consegui abrir essa imagem (use PNG, JPEG ou SVG).".to_string())?;
    let (tw, th) = if banner { (1200u32, 400u32) } else { (512, 512) };
    let (w, h) = (img.width(), img.height());
    let (cw, ch) = if (w as u64) * (th as u64) > (h as u64) * (tw as u64) {
        (((h as u64) * (tw as u64) / th as u64) as u32, h)
    } else {
        (w, ((w as u64) * (th as u64) / tw as u64) as u32)
    };
    let (cw, ch) = (cw.clamp(1, w), ch.clamp(1, h));
    // (zoom, centro x, centro y) da janela de ajuste; sem isso, corta do centro
    let (zoom, ccx, ccy) = crop.map(|(z, x, y)| (z.clamp(1.0, 8.0), x.clamp(0.0, 1.0), y.clamp(0.0, 1.0))).unwrap_or((1.0, 0.5, 0.5));
    let (rw, rh) = (((cw as f32 / zoom) as u32).clamp(1, cw), ((ch as f32 / zoom) as u32).clamp(1, ch));
    let x0 = ((ccx * w as f32 - rw as f32 / 2.0).max(0.0) as u32).min(w - rw);
    let y0 = ((ccy * h as f32 - rh as f32 / 2.0).max(0.0) as u32).min(h - rh);
    let img = img.crop_imm(x0, y0, rw, rh).resize_exact(tw, th, FilterType::Lanczos3);
    if banner {
        let mut out = Vec::new();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 86)
            .encode_image(&DynamicImage::ImageRgb8(img.to_rgb8()))
            .map_err(|e| e.to_string())?;
        return Ok(out);
    }
    let mut png = std::io::Cursor::new(Vec::new());
    img.write_to(&mut png, ImageFormat::Png).map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

/// Botão "Trocar foto" / "Trocar capa" (Administração > Servidor > Geral): abre a janela de ajuste.
pub(crate) fn pick_and_upload(c: &Ctx, banner: bool) {
    let c = c.clone();
    thread::spawn(move || {
        let Some(path) = pick_svg_or_image() else { return };
        let raw = std::fs::read(&path).unwrap_or_default();
        let head = String::from_utf8_lossy(&raw[..raw.len().min(512)]).to_lowercase();
        // SVG e GIF vão como estão, sem janela de ajuste
        if raw.starts_with(b"GIF8") || head.contains("<svg") || (head.contains("<?xml") && head.contains("svg")) {
            return upload(&c, banner, &path, None);
        }
        let Ok(img) = image::load_from_memory(&raw) else {
            return c.server_msg(false, "Não consegui abrir essa imagem (use PNG, JPEG ou SVG).");
        };
        let img = if img.width() > 1100 || img.height() > 1100 { img.thumbnail(1100, 1100) } else { img };
        let rgba = img.to_rgba8();
        let buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(rgba.as_raw(), rgba.width(), rgba.height());
        let what = if banner { "guild-banner" } else { "guild-icon" };
        extras::set_crop_src(path, what);
        let _ = c.ui.upgrade_in_event_loop(move |w| {
            let s = w.global::<Settings>();
            s.set_crop_img(slint::Image::from_rgba8(buf));
            s.set_crop_what(what.into());
            s.set_msg("".into());
            s.set_crop_open(true);
        });
    });
}

/// Salva a foto/capa do servidor com o recorte escolhido (ou do centro).
pub(crate) fn upload(c: &Ctx, banner: bool, path: &std::path::Path, crop: Option<(f32, f32, f32)>) {
    let bytes = match prepare(path, banner, crop) {
        Ok(b) => b,
        Err(e) => return c.settings_result(false, e),
    };
    let gif = bytes.starts_with(b"GIF8");
    if bytes.len() > if gif { 4 * 1024 * 1024 } else { 2 * 1024 * 1024 } {
        return c.settings_result(false, if gif { "GIF grande demais (até 4 MB)." } else { "Imagem grande demais (até 2 MB)." });
    }
    // a janela de ajuste só fecha se o servidor aceitar; na recusa o aviso aparece nela
    let result = send(c, banner, Some(bytes));
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        let s = w.global::<Settings>();
        match result {
            Ok(()) => s.set_crop_open(false),
            Err(e) => {
                s.set_msg_ok(false);
                s.set_msg(e.into());
            }
        }
    });
}

/// Botão "Remover" da foto ou da capa.
pub(crate) fn remove(c: &Ctx, banner: bool) {
    let c = c.clone();
    thread::spawn(move || {
        let _ = send(&c, banner, None);
    });
}

/// Manda para o servidor e mostra o aviso; devolve o erro para quem precisar dele.
fn send(c: &Ctx, banner: bool, bytes: Option<Vec<u8>>) -> Result<(), String> {
    let Some(api) = c.api() else { return Err("Sem conexão com o servidor.".into()) };
    let gid = c.st.lock().unwrap().cur_guild;
    let had = bytes.is_some();
    match api.set_guild_image(gid, banner, bytes.as_deref()) {
        Ok(g) => {
            c.on_event(novinho_proto::Event::GuildUpdate(g));
            let msg = match (banner, had) {
                (false, true) => "Foto do servidor atualizada.",
                (false, false) => "Foto do servidor removida.",
                (true, true) => "Capa do servidor atualizada.",
                (true, false) => "Capa do servidor removida.",
            };
            c.server_msg(true, msg);
            Ok(())
        }
        Err(e) => {
            c.server_msg(false, e.clone());
            Err(e)
        }
    }
}

fn pick_svg_or_image() -> Option<std::path::PathBuf> {
    extras::open_dialog("Imagens (PNG, JPG, GIF, SVG)\0*.png;*.jpg;*.jpeg;*.gif;*.svg\0Todos os arquivos\0*.*\0\0", "Escolha uma imagem\0")
}
