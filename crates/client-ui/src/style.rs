//! Personalização: temas, cantos, balões, hora, fonte, barras, apelidos, sons, foto por canal e
//! moldura. O que é da conta fica em `Look` e vai para o servidor (menos o tamanho da interface).
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, AtomicU16, Ordering},
        Mutex,
    },
    thread,
};

use novinho_client_core::{proto::SOUND_FILES, sync as account_files};
use novinho_client_voice::sound;
use slint::ComponentHandle;

use super::*;

pub const FONTS: [&str; 4] = ["Figtree", "Segoe UI", "Verdana", "Georgia"];

static HOUR12: AtomicBool = AtomicBool::new(false);
/// usuário (minúsculo) → apelido que só eu vejo
static NICKS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
/// nome de exibição → usuário, para as citações (que só trazem o nome)
static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static FRAMES_OF: Mutex<Option<HashMap<String, (i32, String, bool)>>> = Mutex::new(None);

pub fn clock_format() -> &'static str {
    if HOUR12.load(Ordering::Relaxed) {
        "%I:%M %p"
    } else {
        "%H:%M"
    }
}

/// O apelido que dei à pessoa ou o nome dela.
pub fn nick(username: &str, name: &str) -> String {
    NICKS.lock().unwrap().get(&username.to_lowercase()).cloned().unwrap_or_else(|| name.to_string())
}

pub fn remember_names<'a>(people: impl Iterator<Item = (&'a str, &'a str)>) {
    *NAMES.lock().unwrap() = Some(people.map(|(user, name)| (name.to_string(), user.to_string())).collect());
}

pub fn nick_by_name(name: &str) -> String {
    let user = NAMES.lock().unwrap().as_ref().and_then(|m| m.get(name).cloned());
    user.map(|u| nick(&u, name)).unwrap_or_else(|| name.to_string())
}

/// Aplica a parte nova da aparência.
pub fn apply(w: &MainWindow, look: &Look) {
    let t = w.global::<Theme>();
    t.set_preset(look.preset);
    t.set_corners(look.corners);
    t.set_bubbles(look.bubbles);
    t.set_hour12(look.hour12);
    // 240 era a largura padrão antiga: no visual novo o padrão é 272
    t.set_chan_w(if look.chan_w == 240 { 272 } else { look.chan_w.clamp(180, 360) });
    t.set_mem_w(look.mem_w.clamp(180, 360));
    t.set_chan_hidden(look.chan_hidden);
    let second = parse_hex(&look.accent2);
    t.set_has_accent_2(second.is_some());
    t.set_accent_2_custom(second.unwrap_or_default());
    w.global::<Style>().set_accent2(look.accent2.clone().into());
    set_font(w, look.font_family);
    HOUR12.store(look.hour12, Ordering::Relaxed);
    *NICKS.lock().unwrap() = look.nicks.clone();
}

fn set_font(w: &MainWindow, i: i32) {
    let t = w.global::<Theme>();
    let i = i.clamp(0, FONTS.len() as i32 - 1);
    if t.get_font_choice() != i {
        t.set_font_choice(i);
        // as larguras das letras do editor formatado eram da fonte antiga
        richedit::forget_widths();
    }
    t.set_font_family(FONTS[i as usize].into());
}

pub fn collect(w: &MainWindow, look: &mut Look) {
    let t = w.global::<Theme>();
    look.preset = t.get_preset();
    look.corners = t.get_corners();
    look.bubbles = t.get_bubbles();
    look.hour12 = t.get_hour12();
    look.chan_w = t.get_chan_w();
    look.mem_w = t.get_mem_w();
    look.chan_hidden = t.get_chan_hidden();
    look.accent2 = w.global::<Style>().get_accent2().to_string();
    look.font_family = t.get_font_choice();
    look.nicks = NICKS.lock().unwrap().clone();
}

/// Guarda neste PC (o `sync` leva para a conta).
pub fn save(ctx: &Ctx, look: &Look) {
    let Some(user) = ctx.st.lock().unwrap().user.as_ref().map(|u| u.username.clone()) else { return };
    save_look(&user, look);
}

/// Redesenha o que mostra nomes e horas.
pub fn refresh_names(ctx: &Ctx) {
    let ctx = ctx.clone();
    thread::spawn(move || {
        ctx.push_messages();
        ctx.push_members();
        ctx.push_channels();
    });
}

fn frame_entry(username: &str) -> (i32, String, bool) {
    FRAMES_OF.lock().unwrap().as_ref().and_then(|m| m.get(&username.to_lowercase()).cloned()).unwrap_or_default()
}

/// Cor da moldura: as quatro antigas são fixas, a 6 é a que a pessoa escolheu.
fn frame_hex(frame: i32, color: &str) -> String {
    match frame {
        1 => "#f0b232".into(),
        2 => "#22d3ee".into(),
        3 => "#ff5c9d".into(),
        4 => "#23a559".into(),
        _ => color.to_string(),
    }
}

pub fn load_frames(ctx: &Ctx, api: &Api) {
    let Ok(list) = api.avatar_frames() else { return };
    let mine = ctx.st.lock().unwrap().user.as_ref().map(|u| u.username.to_lowercase()).unwrap_or_default();
    let any_rgb = list.iter().any(|f| f.frame == 5);
    let map: HashMap<String, (i32, String, bool)> = list.into_iter().map(|f| (f.username.to_lowercase(), (f.frame, f.color, f.square))).collect();
    let (my_frame, my_color, my_square) = map.get(&mine).cloned().unwrap_or_default();
    *FRAMES_OF.lock().unwrap() = Some(map);
    let _ = ctx.ui.upgrade_in_event_loop(move |w| {
        let f = w.global::<Frames>();
        f.set_mine(my_frame);
        f.set_mine_square(my_square);
        f.set_any_rgb(any_rgb);
        if my_frame > 0 && my_frame != 5 {
            f.set_mine_color(frame_hex(my_frame, &my_color).into());
        }
        f.set_rev(f.get_rev() + 1);
    });
}

// ---------- sons próprios ----------

/// Quem está logado (os sons são de cada conta).
static ACCOUNT: Mutex<String> = Mutex::new(String::new());

/// Ao entrar numa conta. O som escolhido na versão anterior (um só por PC) passa a ser dela.
pub fn set_account(w: &MainWindow, username: &str) {
    *ACCOUNT.lock().unwrap() = username.to_string();
    for (i, name) in [(10, "message.wav"), (11, "mention.wav")] {
        if let (Some(new), Some(root)) = (sound_file(i), std::env::var_os("APPDATA")) {
            let old = PathBuf::from(root).join("Novinho").join("sounds").join(name);
            if old.is_file() && !new.exists() {
                let _ = std::fs::rename(old, new);
            }
        }
    }
    show_sounds(w);
}

/// Os 12 sons, na ordem da tela (e de `SOUND_FILES`).
const SOUNDS: [Sound; 12] = [
    Sound::Join, Sound::Leave, Sound::PeerJoin, Sound::PeerLeave, Sound::MicMute, Sound::MicUnmute,
    Sound::DeafMute, Sound::DeafUnmute, Sound::WatchStart, Sound::WatchStop, Sound::Message, Sound::Mention,
];

/// Sons desligados (bit = posição em `SOUNDS`).
static MUTED: AtomicU16 = AtomicU16::new(0);

fn index(s: Sound) -> usize {
    SOUNDS.iter().position(|x| *x == s).unwrap_or(0)
}

/// Quem vinha da versão antiga desligava os sons em grupos: cada grupo vira os sons dele.
fn muted_from_groups(off: u8) -> u16 {
    [(1u8, 0b11u16), (2, 0b11 << 2), (4, 0b11 << 4), (8, 0b11 << 6), (16, 0b11 << 8)]
        .iter()
        .filter(|(group, _)| off & group != 0)
        .fold(0, |all, (_, bits)| all | bits)
}

fn sound_file(i: usize) -> Option<PathBuf> {
    let account = ACCOUNT.lock().unwrap().clone();
    account_files::file_path(&account, SOUND_FILES.get(i)?).filter(|_| !account.is_empty())
}

/// Tenho a permissão VIP? Sem ela todo som é o Suave; o que estava escolhido fica guardado, sem uso.
static SOUND_VIP: AtomicBool = AtomicBool::new(false);

/// O .wav da própria pessoa, quando ele vale.
fn custom_file(i: usize) -> Option<PathBuf> {
    sound_file(i).filter(|p| SOUND_VIP.load(Ordering::Relaxed) && p.is_file())
}

fn variant_for(vip: bool, chosen: &[u8], i: usize) -> u8 {
    chosen.get(i).copied().filter(|_| vip).unwrap_or(0)
}

pub fn set_sound_vip(ctx: &Ctx, w: &MainWindow, vip: bool) {
    SOUND_VIP.store(vip, Ordering::Relaxed);
    let chosen = ctx.prefs.lock().unwrap().sound_variants.clone();
    for (i, s) in SOUNDS.iter().enumerate() {
        sound::set_variant(*s, variant_for(vip, &chosen, i));
    }
    show_sounds(w);
}

/// Toca o som (o da pessoa, se ela escolheu um), mesmo que esteja desligado. É o botão "Ouvir".
fn preview(i: usize) {
    match custom_file(i) {
        Some(p) => novinho_client_voice::sound::play_file(&p),
        None => novinho_client_voice::sound::play(SOUNDS[i.min(SOUNDS.len() - 1)]),
    }
}

pub fn play_sound(s: Sound) {
    let i = index(s);
    if MUTED.load(Ordering::Relaxed) & (1 << i) == 0 {
        preview(i);
    }
}

pub fn play_notice(mention: bool) {
    play_sound(if mention { Sound::Mention } else { Sound::Message });
}

fn valid_wav(data: &[u8]) -> bool {
    data.len() <= 1024 * 1024 && data.len() > 44 && &data[..4] == b"RIFF" && &data[8..12] == b"WAVE"
}

pub fn show_sounds(w: &MainWindow) {
    let muted = MUTED.load(Ordering::Relaxed);
    let rows: Vec<SoundRow> =
        (0..SOUNDS.len())
            .map(|i| SoundRow { custom: custom_file(i).is_some(), on: muted & (1 << i) == 0, variant: sound::variant(SOUNDS[i]) as i32 })
            .collect();
    w.global::<Style>().set_sounds(model(rows));
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let f = window.global::<Frames>();
    f.on_of(|username, _| frame_entry(&username).0);
    f.on_square_of(|username, _| frame_entry(&username).2);
    f.on_color_of(|username, _| {
        let (frame, color, _) = frame_entry(&username);
        parse_hex(&frame_hex(frame, &color)).unwrap_or_default()
    });
    let c = ctx.clone();
    f.on_pick(move |frame, color, square| {
        let Some(api) = c.api() else { return };
        let color = color.trim().to_lowercase();
        if frame == 6 && parse_hex(&color).is_none() {
            c.toast(false, "Use uma cor no formato #rrggbb.");
            return;
        }
        let c = c.clone();
        thread::spawn(move || match api.set_my_frame(frame, if frame == 6 { &color } else { "" }, square) {
            Ok(()) => load_frames(&c, &api),
            Err(e) => c.toast(false, e),
        });
    });

    let sizes = window.global::<WindowSizes>();
    let c = ctx.clone();
    sizes.on_width_of(move |key| c.prefs.lock().unwrap().window_sizes.get(key.as_str()).map_or(0.0, |s| s.0 as f32));
    let c = ctx.clone();
    sizes.on_height_of(move |key| c.prefs.lock().unwrap().window_sizes.get(key.as_str()).map_or(0.0, |s| s.1 as f32));
    let c = ctx.clone();
    sizes.on_save(move |key, w, h| {
        let mut p = c.prefs.lock().unwrap();
        let size = (w.round() as u32, h.round() as u32);
        if p.window_sizes.insert(key.to_string(), size) != Some(size) {
            save_prefs(&p);
        }
    });

    let s = window.global::<Style>();
    let c = ctx.clone();
    s.on_changed(move || {
        let Some(w) = c.ui.upgrade() else { return };
        set_font(&w, w.global::<Theme>().get_font_choice_wanted());
        HOUR12.store(w.global::<Theme>().get_hour12(), Ordering::Relaxed);
        w.global::<Settings>().invoke_appearance_changed();
        refresh_names(&c);
    });
    let weak = window.as_weak();
    s.on_open_nick(move |username, name| {
        let Some(w) = weak.upgrade() else { return };
        let s = w.global::<Style>();
        s.set_nick_text(NICKS.lock().unwrap().get(&username.to_lowercase()).cloned().unwrap_or_default().into());
        s.set_nick_name(name);
        s.set_nick_user(username);
    });
    let c = ctx.clone();
    s.on_save_nick(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let s = w.global::<Style>();
        let user = s.get_nick_user().to_lowercase();
        let text: String = s.get_nick_text().trim().chars().take(32).collect();
        s.set_nick_user("".into());
        if user.is_empty() {
            return;
        }
        if text.is_empty() {
            NICKS.lock().unwrap().remove(&user);
        } else {
            NICKS.lock().unwrap().insert(user, text);
        }
        w.global::<Settings>().invoke_appearance_changed();
        refresh_names(&c);
    });
    {
        let p = ctx.prefs.lock().unwrap();
        MUTED.store(p.sounds_muted.unwrap_or_else(|| muted_from_groups(p.sounds_off)), Ordering::Relaxed);
    }
    show_sounds(window);
    let c = ctx.clone();
    s.on_pick_sound(move |i| {
        if !SOUND_VIP.load(Ordering::Relaxed) {
            return;
        }
        let c = c.clone();
        thread::spawn(move || {
            let Some(src) = extras::pick_sound() else { return };
            let Some(dest) = sound_file(i as usize) else { return };
            let ok = std::fs::read(&src).ok().filter(|d| valid_wav(d)).is_some_and(|d| {
                dest.parent().is_some_and(|p| std::fs::create_dir_all(p).is_ok()) && std::fs::write(&dest, d).is_ok()
            });
            if !ok {
                c.toast(false, "Use um arquivo .wav de até 1 MB.");
            }
            let _ = c.ui.upgrade_in_event_loop(|w| show_sounds(&w));
        });
    });
    let weak = window.as_weak();
    s.on_default_sound(move |i| {
        if let Some(p) = sound_file(i as usize) {
            let _ = std::fs::remove_file(p);
        }
        if let Some(w) = weak.upgrade() {
            show_sounds(&w);
        }
    });
    s.on_play_sound(|i| preview(i as usize));
    let c = ctx.clone();
    let weak = window.as_weak();
    s.on_set_variant(move |i, v| {
        let Some(s) = SOUNDS.get(i as usize).filter(|_| SOUND_VIP.load(Ordering::Relaxed)) else { return };
        sound::set_variant(*s, v as u8);
        {
            let mut p = c.prefs.lock().unwrap();
            p.sound_variants = SOUNDS.iter().map(|s| sound::variant(*s)).collect();
            save_prefs(&p);
        }
        preview(i as usize);
        if let Some(w) = weak.upgrade() {
            show_sounds(&w);
        }
    });
    let c = ctx.clone();
    let weak = window.as_weak();
    s.on_toggle_sound(move |i, on| {
        let bit = 1u16 << i;
        let muted = if on { MUTED.fetch_and(!bit, Ordering::Relaxed) & !bit } else { MUTED.fetch_or(bit, Ordering::Relaxed) | bit };
        {
            let mut p = c.prefs.lock().unwrap();
            p.sounds_muted = Some(muted);
            save_prefs(&p);
        }
        if let Some(w) = weak.upgrade() {
            show_sounds(&w);
        }
    });
    let weak = window.as_weak();
    s.on_set_accent2(move |hex| {
        let Some(w) = weak.upgrade() else { return };
        if !w.global::<Settings>().get_vip_colors() {
            return;
        }
        let hex = hex.trim().to_lowercase();
        let color = parse_hex(&hex);
        if !hex.is_empty() && color.is_none() {
            return;
        }
        let t = w.global::<Theme>();
        t.set_has_accent_2(color.is_some());
        t.set_accent_2_custom(color.unwrap_or_default());
        w.global::<Style>().set_accent2(hex.into());
        w.global::<Style>().invoke_changed();
    });
    let c = ctx.clone();
    s.on_pick_channel_wallpaper(move || desktop::pick_channel_wallpaper(&c));
    let c = ctx.clone();
    s.on_remove_channel_wallpaper(move || desktop::remove_channel_wallpaper(&c));
}

#[cfg(test)]
mod tests {
    #[test]
    fn sound_choice_only_counts_for_vip() {
        assert_eq!(super::variant_for(true, &[0, 2], 1), 2);
        assert_eq!(super::variant_for(false, &[0, 2], 1), 0);
        assert_eq!(super::variant_for(true, &[], 5), 0);
    }

    use super::*;

    #[test]
    fn grupos_antigos_viram_sons_um_a_um() {
        assert_eq!(muted_from_groups(0), 0);
        // microfone desligado = mutar e desmutar
        assert_eq!(muted_from_groups(4), (1 << index(Sound::MicMute)) | (1 << index(Sound::MicUnmute)));
        assert_eq!(muted_from_groups(1 | 16), (1 << 0) | (1 << 1) | (1 << 8) | (1 << 9));
    }

    #[test]
    fn only_small_wav_files() {
        let mut wav = b"RIFF\0\0\0\0WAVE".to_vec();
        wav.resize(64, 0);
        assert!(valid_wav(&wav));
        assert!(!valid_wav(b"ID3 um mp3 qualquer que passa de quarenta e quatro bytes"));
        wav.resize(2 * 1024 * 1024, 0);
        assert!(!valid_wav(&wav));
    }

    #[test]
    fn nickname_replaces_only_that_person() {
        NICKS.lock().unwrap().insert("ana".into(), "Aninha".into());
        assert_eq!(nick("Ana", "Ana Silva"), "Aninha");
        assert_eq!(nick("bia", "Bia"), "Bia");
        NICKS.lock().unwrap().clear();
    }
}
