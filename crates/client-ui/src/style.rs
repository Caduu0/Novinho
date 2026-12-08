//! Personalização: temas, cantos, balões, hora, fonte, barras, apelidos, sons, foto por canal e
//! moldura. O que é da conta fica em `Look` e vai para o servidor (menos o tamanho da interface).
use std::{
    collections::{BTreeMap, HashMap},
    path::PathBuf,
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    thread,
};

use novinho_client_core::sync as account_files;
use slint::ComponentHandle;

use super::*;

pub const FONTS: [&str; 4] = ["", "Segoe UI", "Verdana", "Georgia"];

static HOUR12: AtomicBool = AtomicBool::new(false);
/// usuário (minúsculo) → apelido que só eu vejo
static NICKS: Mutex<BTreeMap<String, String>> = Mutex::new(BTreeMap::new());
/// nome de exibição → usuário, para as citações (que só trazem o nome)
static NAMES: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);
static FRAMES_OF: Mutex<Option<HashMap<String, i32>>> = Mutex::new(None);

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
    t.set_square_avatar(look.square_avatar);
    t.set_bubbles(look.bubbles);
    t.set_hour12(look.hour12);
    t.set_chan_w(look.chan_w.clamp(180, 360));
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
    look.square_avatar = t.get_square_avatar();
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

pub fn load_frames(ctx: &Ctx, api: &Api) {
    let Ok(list) = api.avatar_frames() else { return };
    let mine = ctx.st.lock().unwrap().user.as_ref().map(|u| u.username.to_lowercase()).unwrap_or_default();
    let map: HashMap<String, i32> = list.into_iter().map(|f| (f.username.to_lowercase(), f.frame)).collect();
    let my_frame = map.get(&mine).copied().unwrap_or(0);
    *FRAMES_OF.lock().unwrap() = Some(map);
    let _ = ctx.ui.upgrade_in_event_loop(move |w| {
        let f = w.global::<Frames>();
        f.set_mine(my_frame);
        f.set_rev(f.get_rev() + 1);
    });
}

// ---------- sons próprios ----------

/// Quem está logado (os sons são de cada conta).
static ACCOUNT: Mutex<String> = Mutex::new(String::new());

/// Ao entrar numa conta. O som escolhido na versão anterior (um só por PC) passa a ser dela.
pub fn set_account(w: &MainWindow, username: &str) {
    *ACCOUNT.lock().unwrap() = username.to_string();
    for mention in [false, true] {
        let name = if mention { "mention.wav" } else { "message.wav" };
        if let (Some(new), Some(root)) = (sound_file(mention), std::env::var_os("APPDATA")) {
            let old = PathBuf::from(root).join("Novinho").join("sounds").join(name);
            if old.is_file() && !new.exists() {
                let _ = std::fs::rename(old, new);
            }
        }
    }
    show_sounds(w);
}

fn sound_file(mention: bool) -> Option<PathBuf> {
    let account = ACCOUNT.lock().unwrap().clone();
    let name = if mention { "mention.wav" } else { "message.wav" };
    account_files::file_path(&account, name).filter(|_| !account.is_empty())
}

pub fn play_notice(mention: bool) {
    match sound_file(mention).filter(|p| p.is_file()) {
        Some(p) => novinho_client_voice::sound::play_file(&p),
        None => novinho_client_voice::sound::play(if mention { Sound::Mention } else { Sound::Message }),
    }
}

fn valid_wav(data: &[u8]) -> bool {
    data.len() <= 1024 * 1024 && data.len() > 44 && &data[..4] == b"RIFF" && &data[8..12] == b"WAVE"
}

pub fn show_sounds(w: &MainWindow) {
    let has = |m| sound_file(m).is_some_and(|p| p.is_file());
    let s = w.global::<Style>();
    s.set_own_message(has(false));
    s.set_own_mention(has(true));
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let f = window.global::<Frames>();
    f.on_of(|username, _| FRAMES_OF.lock().unwrap().as_ref().and_then(|m| m.get(&username.to_lowercase()).copied()).unwrap_or(0));
    let c = ctx.clone();
    f.on_pick(move |frame| {
        let Some(api) = c.api() else { return };
        let c = c.clone();
        thread::spawn(move || match api.set_my_frame(frame) {
            Ok(()) => load_frames(&c, &api),
            Err(e) => c.toast(false, e),
        });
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
    let c = ctx.clone();
    s.on_pick_sound(move |mention| {
        let c = c.clone();
        thread::spawn(move || {
            let Some(src) = extras::pick_sound() else { return };
            let Some(dest) = sound_file(mention) else { return };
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
    s.on_default_sound(move |mention| {
        if let Some(p) = sound_file(mention) {
            let _ = std::fs::remove_file(p);
        }
        if let Some(w) = weak.upgrade() {
            show_sounds(&w);
        }
    });
    s.on_play_sound(play_notice);
    let c = ctx.clone();
    s.on_pick_channel_wallpaper(move || desktop::pick_channel_wallpaper(&c));
    let c = ctx.clone();
    s.on_remove_channel_wallpaper(move || desktop::remove_channel_wallpaper(&c));
}

#[cfg(test)]
mod tests {
    use super::*;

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
