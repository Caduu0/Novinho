//! Mantém as configurações iguais em qualquer PC: puxa ao entrar e depois envia o que mudar.
use std::{
    collections::HashMap,
    path::Path,
    sync::atomic::Ordering,
    thread,
    time::{Duration, SystemTime},
};

use novinho_client_core::sync::{self as account, AccountPrefs, Take};
use slint::ComponentHandle;

use super::*;

const EVERY: Duration = Duration::from_secs(2);

fn gather(ctx: &Ctx, user: &str) -> account::Settings {
    let app = AccountPrefs::from_prefs(&ctx.prefs.lock().unwrap());
    account::Settings { look: load_look(user), app: Some(app), autostart: Some(win::autostart()) }
}

/// Coloca no app o que veio do servidor.
fn apply(ctx: &Ctx, user: &str, s: &account::Settings) {
    save_look(user, &s.look);
    if let Some(app) = &s.app {
        let mut p = ctx.prefs.lock().unwrap();
        app.apply_to(&mut p);
        save_prefs(&p);
    }
    if let Some(on) = s.autostart {
        if on != win::autostart() {
            win::set_autostart(on);
        }
    }
    let (c, look) = (ctx.clone(), s.look.clone());
    let _ = ctx.ui.upgrade_in_event_loop(move |w| {
        apply_look(&w, &look);
        enforce_vip(&c, &w);
        show_prefs(&w, &c);
        style::refresh_names(&c);
    });
}

fn show_prefs(w: &MainWindow, ctx: &Ctx) {
    let p = ctx.prefs.lock().unwrap().clone();
    let s = w.global::<Settings>();
    w.set_ptt(p.ptt);
    ctx.voice_send(VoiceCmd::SetPtt(p.ptt));
    extras::init_hotkey_names(w, &p);
    s.set_overlay_on(p.overlay);
    s.set_overlay_corner(p.overlay_corner as i32);
    s.set_overlay_opacity(p.overlay_opacity.min(100) as i32);
    s.set_mic_volume(p.mic_volume.min(200) as i32);
    s.set_speaker_volume(p.speaker_volume.min(300) as i32);
    novinho_client_voice::set_mic_gain(p.mic_volume);
    ctx.voice_send(VoiceCmd::SetMasterVolume(p.speaker_volume));
    s.set_notify_mentions(p.notify_mentions);
    s.set_notify_messages(p.notify_messages);
    s.set_notify_sound(p.notify_sound);
    s.set_notify_badge(p.notify_badge);
    s.set_notify_popup(p.notify_popup);
    s.set_notify_preview(p.notify_preview);
    s.set_keep_in_tray(p.keep_in_tray);
    s.set_keep_volume(p.keep_volume);
    if !p.keep_volume {
        ctx.restore_pc_volume();
    }
    s.set_autostart(win::autostart());
    s.set_wallpaper_opacity(p.wallpaper_opacity.clamp(10, 100) as i32);
    w.global::<Theme>().set_panel_cover(desktop::panel_cover(p.wallpaper_opacity as i32));
    w.global::<Update>().set_auto(p.auto_update);
    style::show_sounds(w);
    let perms = ctx.st.lock().unwrap().perms.clone();
    admin_ui::set_tabs(&w.global::<Admin>(), admin_ui::build_tabs(&p.admin_tab_order, &p.admin_tab_hidden, &perms));
}

fn hash_of(path: &Path) -> String {
    std::fs::read(path).map(|d| novinho_proto::file_hash(&d)).unwrap_or_default()
}

/// Leva um arquivo deste PC para o servidor (vazio = foi removido).
fn send_file(api: &Api, user: &str, name: &str) -> Option<String> {
    let data = account::file_path(user, name).and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
    api.save_my_file(name, &data).ok()?;
    Some(novinho_proto::file_hash(&data))
}

fn fetch_file(api: &Api, user: &str, name: &str, hash: &str) -> bool {
    let Some(path) = account::file_path(user, name) else { return false };
    if hash.is_empty() {
        let _ = std::fs::remove_file(&path);
        return !path.exists();
    }
    let Ok(data) = api.my_file(name) else { return false };
    path.parent().is_some_and(|d| std::fs::create_dir_all(d).is_ok()) && std::fs::write(path, data).is_ok()
}

/// Primeira sincronização depois de entrar. Falso = sem resposta do servidor (tenta de novo).
fn first(ctx: &Ctx, api: &Api, user: &str, state: &mut account::State) -> bool {
    let Ok(data) = api.my_look() else { return false };
    let Ok(server_files) = api.my_files() else { return false };

    let local = gather(ctx, user);
    let server = account::Settings::from_server(&data, &local);
    let server_text = server.as_ref().map(|s| s.text());
    // se outra conta usou este PC, o que está aqui é dela: não pode subir para esta
    let mine = ctx.prefs.lock().unwrap().sync_owner == user;
    let take = account::pick(&local.text(), state.settings.as_deref().filter(|_| mine), server_text.as_deref());
    if let (Take::Server, Some(s)) = (take, &server) {
        apply(ctx, user, s);
    }
    {
        let mut p = ctx.prefs.lock().unwrap();
        p.sync_owner = user.to_string();
        save_prefs(&p);
    }
    let now = gather(ctx, user).text();
    state.settings = if now == data {
        Some(now)
    } else {
        api.save_my_look(&now).ok().map(|_| now)
    };

    let server: HashMap<String, String> = server_files.into_iter().map(|f| (f.name, f.hash)).collect();
    let mut names: Vec<String> = account::local_files(user).into_iter().map(|f| f.0).collect();
    names.extend(server.keys().cloned());
    names.extend(state.files.keys().cloned());
    names.sort();
    names.dedup();
    let mut changed = false;
    for name in names {
        let Some(path) = account::file_path(user, &name) else { continue };
        let here = hash_of(&path);
        let there = server.get(&name).map(String::as_str);
        match account::pick(&here, state.files.get(&name).map(String::as_str), there) {
            Take::Same => {
                state.files.insert(name, here);
            }
            Take::Local if here.is_empty() && there.is_none() => {
                state.files.remove(&name);
            }
            Take::Local => {
                if let Some(hash) = send_file(api, user, &name) {
                    state.files.insert(name, hash);
                }
            }
            Take::Server => {
                let hash = there.unwrap_or_default().to_string();
                if fetch_file(api, user, &name, &hash) {
                    changed = true;
                    state.files.insert(name, hash);
                }
            }
        }
    }
    if changed {
        ctx.apply_wallpaper();
        let _ = ctx.ui.upgrade_in_event_loop(|w| style::show_sounds(&w));
    }
    account::save_state(user, state);
    true
}

type Seen = HashMap<String, (Option<SystemTime>, u64)>;

/// Envia o que mudou neste PC desde a última vez.
fn push(ctx: &Ctx, api: &Api, user: &str, state: &mut account::State, seen: &mut Seen) {
    let mut dirty = false;
    let now = gather(ctx, user).text();
    if state.settings.as_ref() != Some(&now) && api.save_my_look(&now).is_ok() {
        state.settings = Some(now);
        dirty = true;
    }
    let local = account::local_files(user);
    let mut changed: Vec<String> = Vec::new();
    for (name, path) in &local {
        // só relê o arquivo quando o Windows diz que ele mudou
        let meta = std::fs::metadata(path).map(|m| (m.modified().ok(), m.len())).unwrap_or_default();
        if seen.get(name) != Some(&meta) {
            if state.files.get(name) != Some(&hash_of(path)) {
                changed.push(name.clone());
            } else {
                seen.insert(name.clone(), meta);
            }
        }
    }
    for (name, hash) in &state.files {
        if !hash.is_empty() && !local.iter().any(|(n, _)| n == name) {
            changed.push(name.clone());
        }
    }
    for name in changed {
        if let Some(hash) = send_file(api, user, &name) {
            seen.remove(&name);
            state.files.insert(name, hash);
            dirty = true;
        }
    }
    if dirty {
        account::save_state(user, state);
    }
}

/// Começa a sincronizar a conta que acabou de entrar; para sozinho ao sair dela.
pub fn start(ctx: &Ctx, user: String, generation: u64) {
    let Some(api) = ctx.api() else { return };
    let ctx = ctx.clone();
    thread::spawn(move || {
        let alive = || ctx.generation.load(Ordering::SeqCst) == generation;
        let mut state = account::load_state(&user);
        while alive() && !first(&ctx, &api, &user, &mut state) {
            thread::sleep(Duration::from_secs(20));
        }
        let mut seen = Seen::new();
        while alive() {
            thread::sleep(EVERY);
            if alive() {
                push(&ctx, &api, &user, &mut state, &mut seen);
            }
        }
    });
}
