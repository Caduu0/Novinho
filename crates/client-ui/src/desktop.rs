//! O que conversa com o Windows: avisos de mensagem, a opção que abaixa o volume do PC na call,
//! a transmissão em tela cheia e o plano de fundo personalizado (só deste computador).

use std::{
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
    thread,
    time::Duration,
};

use novinho_client_core::prefs::save_prefs;
use novinho_client_voice::keys;
use novinho_proto::{Id, Message};
use slint::{ComponentHandle, Model};

use super::*;

// ---------------------------------------------------------------- avisos

/// O chat está na tela? (nada por cima: configurações, call, transmissão)
pub(crate) static CHAT_VISIBLE: AtomicBool = AtomicBool::new(false);

/// Vale a pena avisar desta mensagem? Nunca das minhas, nem da conversa que estou olhando.
pub fn wants_notice(mine: bool, mention: bool, on_mention: bool, on_all: bool, looking_at_it: bool) -> bool {
    !mine && !looking_at_it && ((mention && on_mention) || on_all)
}

/// No máximo um som por segundo: uma enxurrada de mensagens não vira metralhadora.
fn ring_now() -> bool {
    static LAST: Mutex<Option<std::time::Instant>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    if last.is_some_and(|t| t.elapsed() < Duration::from_secs(1)) {
        return false;
    }
    *last = Some(std::time::Instant::now());
    true
}

/// O corpo do aviso: o texto da mensagem ou, se só tem anexo, o que foi enviado.
fn notice_text(m: &Message) -> String {
    if !m.content.is_empty() {
        return m.content.clone();
    }
    let list = m.all_attachments();
    let images = list.iter().all(|a| a.image);
    match list.len() {
        0 => String::new(),
        1 => if images { "Enviou uma imagem".into() } else { "Enviou um arquivo".into() },
        n => format!("Enviou {n} {}", if images { "imagens" } else { "anexos" }),
    }
}

impl Ctx {
    /// Mensagem nova: mostra o aviso do Windows se for o caso.
    pub fn notify_message(&self, m: &Message) {
        let (me, current, channel) = {
            let s = self.st.lock().unwrap();
            let Some(me) = s.user.clone() else { return };
            let channel = s.channels.iter().find(|c| c.id == m.channel_id).map(|c| c.name.clone()).unwrap_or_default();
            (me, s.cur_channel, channel)
        };
        let (on_mention, on_all, sound, badge, popup, preview) = {
            let p = self.prefs.lock().unwrap();
            (p.notify_mentions, p.notify_messages, p.notify_sound, p.notify_badge, p.notify_popup, p.notify_preview)
        };
        let mention = extras::mentions_me(&m.content, &me.username) || mentions_my_role(&m.content, &me);
        let front = win::app_in_front();
        // só não avisa de quem está com a conversa na tela, com o app em foco
        let looking = front && current == m.channel_id && CHAT_VISIBLE.load(Ordering::SeqCst);
        // mensagem direta avisa sempre (não depende de menção)
        let direct = self.is_dm(m.channel_id);
        if !wants_notice(m.author.id == me.id, mention, on_mention, on_all || direct, looking) {
            return;
        }
        if popup {
            let title = if direct {
                format!("{} (mensagem direta)", style::nick(&m.author.username, &m.author.display_name))
            } else if mention {
                format!("{} mencionou você em #{channel}", style::nick(&m.author.username, &m.author.display_name))
            } else {
                format!("{} em #{channel}", style::nick(&m.author.username, &m.author.display_name))
            };
            let text = if preview { notice_text(m) } else { "Mensagem nova".into() };
            win::notify(&title, &text);
        }
        if sound && ring_now() {
            style::play_notice(mention);
        }
        // bolinha na barra de tarefas: só quando o Novinho não está na frente
        if badge && !front {
            let _ = self.ui.upgrade_in_event_loop(|_| win::set_badge(true));
        }
    }

    /// Aviso do Windows só quando o app não está na frente (na frente já aparece o aviso do app).
    pub fn notify_if_away(&self, title: &str, text: &str) {
        if self.prefs.lock().unwrap().notify_mentions && !win::app_in_front() {
            win::notify(title, text);
        }
    }

}

// ---------------------------------------------------------------- volume do PC na call

/// "Som > Comunicações" do Windows: 3 = não fazer nada (sem o valor, o padrão abaixa em 80%).
const DUCK_NOTHING: u32 = 3;

impl Ctx {
    /// Antes de entrar numa call: se a opção está ligada, o Windows deixa de abaixar os outros sons.
    /// Guarda o que estava antes para devolver quando a opção for desligada.
    pub fn keep_pc_volume(&self) {
        let mut p = self.prefs.lock().unwrap();
        if !p.keep_volume {
            return;
        }
        let now = win::ducking_preference();
        if now == Some(DUCK_NOTHING) {
            return;
        }
        if !win::set_ducking_preference(Some(DUCK_NOTHING)) {
            return;
        }
        if p.ducking_before.is_none() {
            p.ducking_before = Some(now.map(i64::from).unwrap_or(-1));
            save_prefs(&p);
        }
        drop(p);
        // mexeu numa opção do Windows: a pessoa precisa saber, e saber desfazer
        self.toast(true, "Para o volume do PC não baixar na call, mudei no Windows: Som > Comunicações para \"Não fazer nada\". Dá para desfazer em Voz e vídeo.");
    }

    pub(super) fn restore_pc_volume(&self) {
        let mut p = self.prefs.lock().unwrap();
        if let Some(before) = p.ducking_before.take() {
            win::set_ducking_preference(u32::try_from(before).ok());
            save_prefs(&p);
        }
    }
}

// ---------------------------------------------------------------- tela cheia

static WAS_MAXIMIZED: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Lê o Esc só enquanto há algo aberto que ele possa fechar (fora disso, nada acorda o app).
    static ESC_WATCH: slint::Timer = slint::Timer::default();
}

/// Esc fecha a camada de cima do app, uma por vez (a ordem fica na função `escape` da tela).
/// Lido direto do teclado: vale sem depender de onde está o foco, e não passa por cima
/// de janelas do Windows (Abrir arquivo) nem da gravação de atalhos (onde Esc cancela).
fn watch_escape(w: &MainWindow, on: bool) {
    let weak = w.as_weak();
    ESC_WATCH.with(|timer| {
        if !on {
            timer.stop();
            return;
        }
        let was_down = std::cell::Cell::new(keys::chord_down(0x1B));
        let was_capturing = std::cell::Cell::new(false);
        timer.start(slint::TimerMode::Repeated, Duration::from_millis(30), move || {
            let Some(w) = weak.upgrade() else { return };
            let s = w.global::<Settings>();
            let capturing = s.get_hk_capturing() != 0 || s.get_capturing();
            let down = keys::chord_down(0x1B) && win::main_in_front();
            let pressed = down && !was_down.get();
            was_down.set(down);
            // o Esc que cancela a gravação de um atalho não pode fechar mais nada
            let skip = capturing || was_capturing.get();
            was_capturing.set(capturing);
            if pressed && !skip {
                w.invoke_escape();
            }
        });
    });
}

/// Põe a janela no monitor inteiro, ou devolve ao que era. Vale para o F11, a call e o acesso remoto:
/// a memória de "estava maximizada" é uma só, e quem já estava em tela cheia não a perde.
pub(crate) fn window_fullscreen(window: &slint::Window, on: bool) {
    if window.is_fullscreen() == on {
        return;
    }
    if on {
        let maximized = window.is_maximized();
        WAS_MAXIMIZED.store(maximized, Ordering::SeqCst);
        if maximized {
            win::unmaximize_now(window);
        }
    }
    window.set_fullscreen(on);
    if !on && WAS_MAXIMIZED.load(Ordering::SeqCst) {
        window.set_maximized(true);
    }
}

/// Tela cheia da call: só o vídeo (a transmissão ou uma câmera) ou a call inteira, sem os painéis do app.
pub(crate) fn set_fullscreen(w: &MainWindow, on: bool) {
    let s = w.global::<Share>();
    if s.get_fullscreen() == on {
        return;
    }
    let call = w.global::<Call>();
    if on {
        let users: Vec<CallUser> = call.get_users().iter().collect();
        call.set_full(cam_target(&call.get_focus(), &w.get_username(), &users));
    }
    s.set_fullscreen(on);
    window_fullscreen(w.window(), on);
}

/// De quem é a câmera que a tela cheia mostra: a pessoa em destaque; sem destaque, a única câmera
/// ligada além da minha (`me` = meu nome de exibição); com várias, ninguém (vai a call inteira).
fn cam_target(focus: &str, me: &str, users: &[CallUser]) -> SharedString {
    let mut on = users.iter().filter(|u| u.has_cam && !u.has_screen);
    let one = if focus.is_empty() {
        let mut others = on.filter(|u| u.name != me);
        others.next().filter(|_| others.next().is_none())
    } else {
        on.find(|u| u.username == focus)
    };
    one.map(|u| u.username.clone()).unwrap_or_default()
}

/// A câmera em tela cheia desligou ou a pessoa saiu: volta para a call inteira.
pub(crate) fn check_cam_full(w: &MainWindow) {
    let call = w.global::<Call>();
    let full = call.get_full();
    if !full.is_empty() && !call.get_users().iter().any(|u| u.username == full && u.has_cam) {
        call.set_full(SharedString::new());
    }
}

#[cfg(test)]
mod fullscreen_tests {
    use super::*;

    #[test]
    fn a_tela_cheia_escolhe_a_camera_certa() {
        let u = |n: &str, cam: bool| CallUser { username: n.into(), name: n.into(), has_cam: cam, ..Default::default() };
        let one = [u("eu", true), u("bia", true), u("dani", false)];
        assert_eq!(cam_target("", "eu", &one), "bia"); // a única câmera além da minha
        assert_eq!(cam_target("eu", "eu", &one), "eu"); // a minha, só se eu a destacar
        assert_eq!(cam_target("dani", "eu", &one), ""); // destaque sem câmera: a call inteira
        let two = [u("bia", true), u("caio", true)];
        assert_eq!(cam_target("", "eu", &two), ""); // várias: a call inteira
        assert_eq!(cam_target("caio", "eu", &two), "caio");
        let sharing = [CallUser { has_screen: true, ..u("eu", true) }];
        assert_eq!(cam_target("eu", "eu", &sharing), ""); // a prévia da minha tela não é câmera
    }
}

// ---------------------------------------------------------------- plano de fundo

/// Um arquivo por conta: mantém "." e "_" (nomes de usuário os aceitam, e "a.b" não é "a_b").
/// A opacidade escolhida é da foto: o que falta para 100% é o quanto os painéis a cobrem.
pub(super) fn panel_cover(opacity: i32) -> f32 {
    1.0 - opacity.clamp(10, 100) as f32 / 100.0
}

fn wallpaper_path(username: &str) -> Option<PathBuf> {
    novinho_client_core::sync::file_path(username, "wallpaper.jpg")
}

/// Reduz para o tamanho de uma tela (o app desenha na CPU) e grava como JPEG.
fn save_wallpaper(src: &std::path::Path, dest: &std::path::Path) -> Result<(), String> {
    let img = image::open(src).map_err(|_| "Não consegui abrir essa imagem (use PNG, JPG ou WebP).".to_string())?;
    let img = if img.width() > 1920 || img.height() > 1200 { img.thumbnail(1920, 1200) } else { img };
    if let Some(dir) = dest.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    img.to_rgb8().save_with_format(dest, image::ImageFormat::Jpeg).map_err(|e| e.to_string())
}

/// Foto só de um canal (mesmo lugar da geral).
fn channel_wallpaper_path(username: &str, channel: i64) -> Option<PathBuf> {
    novinho_client_core::sync::file_path(username, &format!("wallpaper.c{channel}.jpg"))
}

/// Último plano de fundo desenhado: trocar de canal não relê a mesma foto.
static SHOWN: std::sync::Mutex<Option<(PathBuf, Option<std::time::SystemTime>)>> = std::sync::Mutex::new(None);

fn who_and_where(c: &Ctx) -> (Option<String>, bool, i64) {
    let s = c.st.lock().unwrap();
    (s.user.as_ref().map(|u| u.username.clone()), s.perms.contains("custom_background"), s.cur_channel)
}

pub fn pick_channel_wallpaper(c: &Ctx) {
    let c = c.clone();
    thread::spawn(move || {
        let (username, allowed, channel) = who_and_where(&c);
        if !allowed || channel == 0 {
            return;
        }
        let Some(src) = extras::pick_file() else { return };
        let Some(dest) = username.and_then(|u| channel_wallpaper_path(&u, channel)) else { return };
        match save_wallpaper(&src, &dest) {
            Ok(()) => {
                c.apply_wallpaper();
                c.toast(true, "Foto deste canal atualizada.");
            }
            Err(e) => c.toast(false, e),
        }
    });
}

pub fn remove_channel_wallpaper(c: &Ctx) {
    let (username, _, channel) = who_and_where(c);
    if let Some(p) = username.and_then(|u| channel_wallpaper_path(&u, channel)) {
        let _ = std::fs::remove_file(p);
    }
    c.apply_wallpaper();
}

impl Ctx {
    /// Mostra (ou tira) o meu plano de fundo conforme a permissão e o arquivo deste computador:
    /// a foto do canal aberto, se houver; senão a geral.
    pub fn apply_wallpaper(&self) {
        self.show_wallpaper(true);
    }

    /// Depois de trocar de canal.
    pub fn follow_wallpaper(&self) {
        self.show_wallpaper(false);
    }

    fn show_wallpaper(&self, force: bool) {
        let (username, allowed, channel) = who_and_where(self);
        let username = username.filter(|_| allowed);
        let general = username.as_deref().and_then(wallpaper_path).filter(|p| p.is_file());
        let own = username.as_deref().and_then(|u| channel_wallpaper_path(u, channel)).filter(|p| p.is_file());
        let (has_general, has_own) = (general.is_some(), own.is_some());
        let path = own.or(general);
        let key = path.as_ref().map(|p| (p.clone(), std::fs::metadata(p).and_then(|m| m.modified()).ok()));
        let same = {
            let mut shown = SHOWN.lock().unwrap();
            let same = !force && *shown == key;
            *shown = key;
            same
        };
        if same {
            return;
        }
        let pixels = path.and_then(|p| image::open(p).ok()).map(|i| i.to_rgba8());
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let s = w.global::<Settings>();
            s.set_can_wallpaper(allowed);
            let style = w.global::<Style>();
            style.set_general_wallpaper(has_general);
            style.set_channel_wallpaper(has_own);
            let image = pixels.map(|p| {
                slint::Image::from_rgba8(slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(p.as_raw(), p.width(), p.height()))
            });
            s.set_has_wallpaper(image.is_some());
            w.global::<Theme>().set_wallpaper_on(image.is_some());
            s.set_wallpaper(image.unwrap_or_default());
        });
    }
}

// ---------------------------------------------------------------- ligações com a tela

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Settings>();
    {
        let p = ctx.prefs.lock().unwrap();
        s.set_notify_mentions(p.notify_mentions);
        s.set_notify_messages(p.notify_messages);
        s.set_notify_sound(p.notify_sound);
        s.set_notify_badge(p.notify_badge);
        s.set_notify_popup(p.notify_popup);
        s.set_notify_preview(p.notify_preview);
        s.set_keep_volume(p.keep_volume);
        s.set_keep_in_tray(p.keep_in_tray);
        let c = ctx.clone();
        s.on_keep_in_tray_changed(move |on| {
            let mut p = c.prefs.lock().unwrap();
            p.keep_in_tray = on;
            save_prefs(&p);
        });
        s.set_autostart(win::autostart());
        let c = ctx.clone();
        let w = window.as_weak();
        s.on_autostart_changed(move |on| {
            if !win::set_autostart(on) {
                c.toast(false, "O Windows não deixou mudar a abertura automática.");
                if let Some(w) = w.upgrade() {
                    w.global::<Settings>().set_autostart(win::autostart());
                }
            }
        });
        s.set_wallpaper_opacity(p.wallpaper_opacity.clamp(10, 100) as i32);
        window.global::<Theme>().set_panel_cover(panel_cover(p.wallpaper_opacity as i32));
        let c = ctx.clone();
        let w = window.as_weak();
        s.on_wallpaper_opacity_changed(move || {
            let Some(w) = w.upgrade() else { return };
            let s = w.global::<Settings>();
            // abaixo de 10% a foto some: para isso existe o "Remover"
            let v = s.get_wallpaper_opacity().clamp(10, 100);
            s.set_wallpaper_opacity(v);
            w.global::<Theme>().set_panel_cover(panel_cover(v));
            let mut p = c.prefs.lock().unwrap();
            p.wallpaper_opacity = v as u8;
            save_prefs(&p);
        });
    }
    {
        let c = ctx.clone();
        let w = window.as_weak();
        s.on_notify_changed(move || {
            let Some(w) = w.upgrade() else { return };
            let s = w.global::<Settings>();
            let mut p = c.prefs.lock().unwrap();
            p.notify_mentions = s.get_notify_mentions();
            p.notify_messages = s.get_notify_messages();
            p.notify_sound = s.get_notify_sound();
            p.notify_badge = s.get_notify_badge();
            p.notify_popup = s.get_notify_popup();
            p.notify_preview = s.get_notify_preview();
            save_prefs(&p);
            if !p.notify_badge {
                win::set_badge(false);
            }
        });
        let c = ctx.clone();
        s.on_keep_volume_changed(move |on| {
            {
                let mut p = c.prefs.lock().unwrap();
                p.keep_volume = on;
                save_prefs(&p);
            }
            if on {
                c.keep_pc_volume();
            } else {
                c.restore_pc_volume();
            }
        });
    }
    {
        let c = ctx.clone();
        s.on_pick_wallpaper(move || {
            let c = c.clone();
            thread::spawn(move || {
                let Some(src) = extras::pick_file() else { return };
                let (username, allowed) = {
                    let s = c.st.lock().unwrap();
                    (s.user.as_ref().map(|u| u.username.clone()), s.perms.contains("custom_background"))
                };
                if !allowed {
                    c.toast(false, "Você não tem a permissão \"Plano de fundo personalizado\".");
                    return;
                }
                let Some(dest) = username.and_then(|u| wallpaper_path(&u)) else { return };
                match save_wallpaper(&src, &dest) {
                    Ok(()) => {
                        c.apply_wallpaper();
                        c.toast(true, "Plano de fundo atualizado.");
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        });
        let c = ctx.clone();
        s.on_remove_wallpaper(move || {
            let username = c.st.lock().unwrap().user.as_ref().map(|u| u.username.clone());
            if let Some(p) = username.and_then(|u| wallpaper_path(&u)) {
                let _ = std::fs::remove_file(p);
            }
            c.apply_wallpaper();
            c.toast(true, "Plano de fundo removido.");
        });
    }
    window.on_chat_visible_changed(|on| CHAT_VISIBLE.store(on, Ordering::SeqCst));
    {
        // liga/desliga a leitura do Esc conforme haja algo aberto para fechar
        let w = window.as_weak();
        window.global::<Keys>().on_esc_armed_changed(move |on| {
            if let Some(w) = w.upgrade() {
                watch_escape(&w, on);
            }
        });
    }
    {
        let w = window.as_weak();
        window.global::<Share>().on_set_fullscreen(move |on| {
            if let Some(w) = w.upgrade() {
                set_fullscreen(&w, on);
            }
        });
    }
    {
        // a câmera que cobre o monitor vem na resolução cheia; as outras seguem reduzidas
        let c = ctx.clone();
        window.global::<Call>().on_full_changed(move |username| {
            let st = c.st.lock().unwrap();
            let id = st.voice_states.iter().find(|v| v.user.username == username.as_str()).and_then(|v| st.peer_ids.get(&v.user.display_name));
            novinho_client_voice::viewer::set_wide_cam(id.map(String::as_str).unwrap_or_default());
        });
    }
}

/// Quem um moderador mutou na minha call: (identidade no LiveKit, (microfone, fone)).
pub fn silenced_in(states: &[VoiceState], channel: Id) -> std::collections::HashMap<String, (bool, bool)> {
    states
        .iter()
        .filter(|v| channel != 0 && v.channel_id == channel && (v.forced_mic || v.forced_deaf))
        .map(|v| (v.user.id.to_string(), (v.forced_mic, v.forced_deaf)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use novinho_proto::User;

    #[test]
    fn notices_only_what_the_person_asked_for_and_is_not_looking_at() {
        assert!(wants_notice(false, true, true, false, false)); // menção
        assert!(!wants_notice(false, true, false, false, false)); // menção desligada
        assert!(wants_notice(false, false, true, true, false)); // todas
        assert!(!wants_notice(false, false, true, false, false)); // comum, só menções
        assert!(!wants_notice(true, true, true, true, false)); // minha
        assert!(!wants_notice(false, true, true, true, true)); // estou olhando
    }

    #[test]
    fn full_opacity_leaves_the_photo_uncovered() {
        assert_eq!(super::panel_cover(100), 0.0);
        assert!(super::panel_cover(10) > 0.89);
    }

    #[test]
    fn silenced_lists_only_forced_people_of_my_call() {

        let v = |id, channel_id, mic, deaf| VoiceState {
            channel_id,
            user: User { id, username: String::new(), display_name: String::new(), role: Default::default(), avatar: None },
            forced_mic: mic,
            forced_deaf: deaf,
            since: 0,
            status: Default::default(),
        };
        let states = [v(1, 7, true, false), v(2, 7, false, false), v(3, 8, true, true), v(4, 7, false, true)];
        let got = silenced_in(&states, 7);
        assert_eq!(got.len(), 2);
        assert_eq!(got["1"], (true, false));
        assert_eq!(got["4"], (false, true));
        assert!(silenced_in(&states, 0).is_empty());
    }
}
