//! Acesso remoto: pedir (botão direito em alguém da call), permitir e falar a senha, ou dar o
//! controle deste PC com um aviso sempre por cima. O vídeo e os comandos passam pela sala do `client_voice::remote`.
use std::{
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::{Duration, Instant},
};

use novinho_client_voice::{
    keys::key_down,
    screen::{list_sources, SourceInfo},
    remote::{self as link, RemoteEvent, RemoteHandle},
};
use novinho_proto::Id;
use serde::{Deserialize, Serialize};
use slint::{
    winit_030::{
        winit::{
            dpi::PhysicalPosition,
            event::{ElementState, WindowEvent},
            platform::{scancode::PhysicalKeyExtScancode, windows::WindowExtWindows},
            raw_window_handle::{HasWindowHandle, RawWindowHandle},
        },
        WinitWindowAccessor,
    },
    ComponentHandle, SharedString, Timer, TimerMode,
};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Media::{timeBeginPeriod, timeEndPeriod},
    UI::WindowsAndMessaging::{
        ClipCursor, GetCursorPos, GetWindowLongPtrW, SetCursorPos, SetWindowLongPtrW, SetWindowPos, GWL_EXSTYLE, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW,
    },
};

use crate::{inject, model, quit, win, Ctx, MainWindow, Remote, RemoteBanner};

/// Texto copiado maior que isto não vai para o outro PC (um pacote não aguenta).
const CLIP_MAX: usize = 60_000;
/// Quanto espero o "Permitir".
const ASK_WAIT: Duration = Duration::from_secs(60);
/// Quanto a senha vale.
const PIN_WAIT: Duration = Duration::from_secs(120);

/// A tecla J (Ctrl+Alt+J = modo jogo).
const SCAN_J: u32 = 0x24;
/// Quadros desenhados desde o último segundo.
static FRAMES: AtomicU32 = AtomicU32::new(0);
static WAS_MAXIMIZED: AtomicBool = AtomicBool::new(false);
/// Para soltar o mouse do modo jogo.
static GRAB: Mutex<Option<Arc<AtomicBool>>> = Mutex::new(None);

/// O que um PC manda para o outro.
#[derive(Serialize, Deserialize, Debug, PartialEq)]
enum Msg {
    /// Do controlado: o que está permitido e que telas existem.
    State { clip: bool, paused: bool, screens: Vec<String>, screen: usize },
    Move { x: f32, y: f32 },
    /// Modo jogo: quanto o mouse andou, e clique sem mudar o ponteiro de lugar.
    Rel { dx: i32, dy: i32 },
    Click { button: u8, down: bool },
    Button { x: f32, y: f32, button: u8, down: bool },
    Wheel { dx: i32, dy: i32 },
    Key { scan: u16, extended: bool, down: bool },
    ReleaseAll,
    Screen(usize),
    Clip(String),
}

#[derive(Clone, Copy)]
struct Perms {
    mouse: bool,
    keys: bool,
    clip: bool,
    /// Quem controla pode trocar a tela mostrada.
    screen: bool,
}

struct Host {
    perms: Perms,
    paused: bool,
    screens: Vec<SourceInfo>,
    screen: usize,
    held: inject::Held,
}

struct Live {
    session: Id,
    handle: RemoteHandle,
    /// `Some` = este é o PC controlado.
    host: Option<Host>,
    /// Copiar e colar ligado (no controlado vale a permissão; no outro, o que ele avisou).
    clip: bool,
    /// Último texto visto ou recebido, para não ficar devolvendo o mesmo.
    last_clip: String,
    since: Instant,
    stop: Arc<AtomicBool>,
}

#[derive(Default)]
struct Flow {
    /// Pediram para controlar este PC e ainda não respondi.
    asking: Option<(Id, String, Instant)>,
    /// Permiti: a senha está na tela, esperando a outra pessoa digitar.
    giving: Option<(Id, String, Instant)>,
    /// Pedi para controlar e estou esperando o "Permitir".
    waiting: Option<(Id, String, Instant)>,
    /// Permitiram: estou digitando a senha.
    typing: Option<(Id, String, Instant)>,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);
static FLOW: Mutex<Flow> = Mutex::new(Flow { asking: None, giving: None, waiting: None, typing: None });
/// Reaberto como administrador: o próximo pedido já vem com a chave ligada.
static REOPEN: AtomicBool = AtomicBool::new(false);

thread_local! {
    static BANNER: std::cell::RefCell<Option<RemoteBanner>> = const { std::cell::RefCell::new(None) };
}

/// Lê os argumentos de quando o Novinho se reabre como administrador.
pub fn startup_args() -> bool {
    let found = std::env::args().any(|a| a == "--remoto");
    REOPEN.store(found, Ordering::SeqCst);
    found
}

fn clock(secs: u64) -> String {
    if secs >= 3600 {
        format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
    } else {
        format!("{:02}:{:02}", secs / 60, secs % 60)
    }
}

fn ui(c: &Ctx, f: impl FnOnce(&MainWindow) + Send + 'static) {
    let _ = c.ui.upgrade_in_event_loop(move |w| f(&w));
}

/// Pergunta ao servidor se o dono liberou pedir acesso (aceitar pedidos não precisa disso).
pub(crate) fn refresh(c: &Ctx) {
    let c = c.clone();
    thread::spawn(move || {
        let Some(api) = c.api() else { return };
        // sem resposta (queda de rede, servidor antigo): fica como estava
        let Ok(allowed) = api.remote_access().map(|a| a.allowed) else { return };
        if !allowed {
            if LIVE.lock().unwrap().as_ref().is_some_and(|l| l.host.is_none()) {
                end(&c, Some("O seu acesso remoto foi bloqueado."));
            }
            cancel_request(&c);
        }
        ui(&c, move |w| {
            let r = w.global::<Remote>();
            r.set_allowed(allowed);
            if !allowed {
                r.set_confirm(SharedString::new());
            }
        });
    });
}

/// Saí da conta: nada fica de pé.
pub(crate) fn reset(c: &Ctx) {
    end(c, None);
    *FLOW.lock().unwrap() = Flow::default();
    ui(c, |w| {
        let r = w.global::<Remote>();
        r.set_allowed(false);
        r.set_confirm(SharedString::new());
        clear_flow(&r);
    });
}

/// Fecha todas as janelas de pedido e senha.
fn clear_flow(r: &Remote) {
    r.set_busy(false);
    r.set_asking(SharedString::new());
    r.set_giving(SharedString::new());
    r.set_waiting(SharedString::new());
    r.set_typing(SharedString::new());
    set_digits(r, "");
}

/// A senha nas 4 caixinhas.
fn digits4(pin: &str) -> Vec<SharedString> {
    let mut list: Vec<SharedString> = pin.chars().filter(char::is_ascii_digit).take(4).map(|c| c.to_string().into()).collect();
    list.resize(4, SharedString::new());
    list
}

fn set_digits(r: &Remote, pin: &str) {
    r.set_pin(pin.into());
    r.set_digits(model(digits4(pin)));
}

/// Já há um acesso ou um pedido no meio do caminho.
fn busy() -> bool {
    if LIVE.lock().unwrap().is_some() {
        return true;
    }
    let flow = FLOW.lock().unwrap();
    flow.asking.is_some() || flow.giving.is_some() || flow.waiting.is_some() || flow.typing.is_some()
}

/// Cliquei em "Solicitar".
fn request(c: &Ctx, username: String) {
    if busy() {
        ui(c, |w| w.global::<Remote>().set_msg("Já existe um acesso em andamento.".into()));
        return;
    }
    let Some(api) = c.api() else { return };
    let c = c.clone();
    ui(&c, |w| w.global::<Remote>().set_busy(true));
    thread::spawn(move || {
        let res = api.remote_request(&username);
        if let Ok(r) = &res {
            FLOW.lock().unwrap().waiting = Some((r.session, r.host_name.clone(), Instant::now()));
        }
        ui(&c, move |w| {
            let r = w.global::<Remote>();
            r.set_busy(false);
            match res {
                Ok(resp) => {
                    r.set_confirm(SharedString::new());
                    r.set_msg(SharedString::new());
                    r.set_waiting(resp.host_name.into());
                }
                Err(e) => r.set_msg(e.into()),
            }
        });
    });
}

/// Desisti do pedido (esperando o "Permitir" ou digitando a senha).
fn cancel_request(c: &Ctx) {
    let gone = {
        let mut flow = FLOW.lock().unwrap();
        flow.waiting.take().or_else(|| flow.typing.take())
    };
    ui(c, |w| {
        let r = w.global::<Remote>();
        r.set_waiting(SharedString::new());
        r.set_typing(SharedString::new());
    });
    if let (Some((session, ..)), Some(api)) = (gone, c.api()) {
        thread::spawn(move || api.remote_end(session));
    }
}

/// Fechei a janela da senha antes de alguém entrar.
fn cancel_pin(c: &Ctx) {
    let gone = FLOW.lock().unwrap().giving.take();
    ui(c, |w| w.global::<Remote>().set_giving(SharedString::new()));
    if let (Some((session, ..)), Some(api)) = (gone, c.api()) {
        thread::spawn(move || api.remote_end(session));
    }
}

/// Alguém da call quer controlar este PC.
pub(crate) fn requested(c: &Ctx, session: Id, from: String) {
    // o aviso vai para todos os meus aparelhos: quem responde é o que está na call
    if c.st.lock().unwrap().voice_channel == 0 {
        return;
    }
    let Some(api) = c.api() else { return };
    if busy() {
        thread::spawn(move || api.remote_answer(session, false));
        return;
    }
    FLOW.lock().unwrap().asking = Some((session, from.clone(), Instant::now()));
    c.notify_if_away("Acesso remoto", &format!("{from} quer acessar o seu PC."));
    ui(c, move |w| {
        let r = w.global::<Remote>();
        r.set_msg(SharedString::new());
        r.set_asking(from.into());
        win::show_window();
    });
}

/// Cliquei em "Permitir" ou "Recusar".
fn answer(c: &Ctx, w: &MainWindow, allow: bool) {
    let r = w.global::<Remote>();
    let Some((session, guest, since)) = FLOW.lock().unwrap().asking.take() else {
        r.set_asking(SharedString::new());
        return;
    };
    r.set_asking(SharedString::new());
    r.set_msg(SharedString::new());
    let Some(api) = c.api() else { return };
    if allow {
        FLOW.lock().unwrap().giving = Some((session, guest.clone(), since));
        set_digits(&r, "");
        r.set_giving(guest.into());
    }
    let c = c.clone();
    thread::spawn(move || match api.remote_answer(session, allow) {
        Ok(resp) if allow => {
            match FLOW.lock().unwrap().giving.as_mut() {
                Some(g) if g.0 == session => g.2 = Instant::now(),
                _ => return,
            }
            ui(&c, move |w| set_digits(&w.global::<Remote>(), &resp.pin));
        }
        Ok(_) => {}
        Err(e) => {
            cancel_pin(&c);
            c.toast(false, format!("Acesso remoto: {e}"));
        }
    });
}

/// A senha certa foi digitada do outro lado: abro a sala e mostro o aviso.
fn begin_host(c: &Ctx, session: Id, guest: String, url: String, token: String) {
    let c = c.clone();
    let weak = c.ui.clone();
    let _ = weak.upgrade_in_event_loop(move |w| {
        let r = w.global::<Remote>();
        r.set_giving(SharedString::new());
        set_digits(&r, "");
        let perms = Perms { mouse: r.get_p_mouse(), keys: r.get_p_keys(), clip: r.get_p_clip(), screen: r.get_p_screen() };
        let sound = r.get_p_sound();
        thread::spawn(move || {
            let Some(api) = c.api() else { return };
            let screens = list_sources().1;
            let Some(first) = screens.first().map(|s| s.id) else {
                let _ = api.remote_end(session);
                return c.toast(false, "Não encontrei nenhuma tela para mostrar.");
            };
            let (tx, rx) = mpsc::channel();
            let handle = link::host(url, token, first, sound, tx);
            let count = screens.len();
            let host = Host { perms, paused: false, screens, screen: 0, held: Default::default() };
            start(&c, session, handle, Some(host), perms.clip, rx);
            let c2 = c.clone();
            let _ = slint::invoke_from_event_loop(move || show_banner(&c2, &guest, count));
        });
    });
}

/// Permitiram o meu pedido: falta a senha.
pub(crate) fn pin_wanted(c: &Ctx, session: Id) {
    let name = {
        let mut flow = FLOW.lock().unwrap();
        let Some((id, name, _)) = flow.waiting.take_if(|w| w.0 == session) else { return };
        flow.typing = Some((id, name.clone(), Instant::now()));
        name
    };
    c.notify_if_away("Acesso remoto", &format!("{name} permitiu: digite a senha."));
    ui(c, move |w| {
        let r = w.global::<Remote>();
        r.set_msg(SharedString::new());
        set_digits(&r, "");
        r.set_typing(name.into());
        r.set_waiting(SharedString::new());
    });
}

/// Mandei a senha.
fn submit_pin(c: &Ctx, pin: String) {
    let Some((session, name, _)) = FLOW.lock().unwrap().typing.clone() else { return };
    if pin.len() != 4 {
        ui(c, |w| w.global::<Remote>().set_msg("A senha tem 4 números.".into()));
        return;
    }
    let Some(api) = c.api() else { return };
    let c = c.clone();
    ui(&c, |w| w.global::<Remote>().set_busy(true));
    thread::spawn(move || match api.remote_pin(session, &pin) {
        Ok(resp) => {
            FLOW.lock().unwrap().typing = None;
            view(&c, session, name, resp.url, resp.token);
        }
        Err(e) => {
            // "... cancelado" (3 erros, vencido): o pedido acabou, a janela fecha e o motivo vai no aviso
            let (dead, open) = {
                let mut flow = FLOW.lock().unwrap();
                let dead = e.contains("cancelado") && flow.typing.take_if(|t| t.0 == session).is_some();
                (dead, flow.typing.as_ref().is_some_and(|t| t.0 == session))
            };
            if !open {
                c.toast(false, format!("Acesso remoto: {e}"));
            }
            ui(&c, move |w| {
                let r = w.global::<Remote>();
                r.set_busy(false);
                if dead {
                    clear_flow(&r);
                }
                set_digits(&r, "");
                r.set_msg(e.into());
            });
        }
    });
}

/// Começo a ver a tela do outro PC.
fn view(c: &Ctx, session: Id, name: String, url: String, token: String) {
    let (tx, rx) = mpsc::channel();
    let handle = link::view(url, token, tx);
    start(c, session, handle, None, false, rx);
    ui(c, move |w| {
        let r = w.global::<Remote>();
        r.set_msg(SharedString::new());
        clear_flow(&r);
        r.set_peer(name.into());
        r.set_elapsed("00:00".into());
        r.set_paused(false);
        r.set_has_frame(false);
        r.set_screens(model(Vec::new()));
        r.set_screen(0);
        r.set_fps(0);
        FRAMES.store(0, Ordering::Relaxed);
        r.set_viewing(true);
    });
}

/// Resposta do servidor: me recusaram, ou a senha que mostrei foi digitada certa.
pub(crate) fn answered(c: &Ctx, session: Id, accepted: bool, url: String, token: String) {
    let (refused, guest) = {
        let mut flow = FLOW.lock().unwrap();
        if accepted {
            (None, flow.giving.take_if(|g| g.0 == session).map(|g| g.1))
        } else {
            (flow.waiting.take_if(|w| w.0 == session).map(|w| w.1), None)
        }
    };
    if let Some(guest) = guest {
        begin_host(c, session, guest, url, token);
    }
    if let Some(name) = refused {
        ui(c, |w| w.global::<Remote>().set_waiting(SharedString::new()));
        c.toast(false, format!("{name} recusou o acesso."));
    }
}

/// Guarda a conexão e liga o que acompanha: eventos, área de transferência e o atalho de encerrar.
fn start(c: &Ctx, session: Id, handle: RemoteHandle, host: Option<Host>, clip: bool, rx: mpsc::Receiver<RemoteEvent>) {
    let stop = Arc::new(AtomicBool::new(false));
    let hosting = host.is_some();
    let last_clip = clipboard_text().unwrap_or_default();
    *LIVE.lock().unwrap() = Some(Live { session, handle, host, clip, last_clip, since: Instant::now(), stop: stop.clone() });
    let c2 = c.clone();
    thread::spawn(move || pump(&c2, session, rx));
    let stop2 = stop.clone();
    thread::spawn(move || watch_clipboard(session, &stop2));
    if hosting {
        let stop2 = stop.clone();
        thread::spawn(move || watch_owner(session, &stop2));
        let c2 = c.clone();
        thread::spawn(move || {
            while !stop.load(Ordering::SeqCst) {
                // Ctrl + Alt + Esc
                if key_down(0x11) && key_down(0x12) && key_down(0x1B) {
                    end(&c2, Some("Acesso remoto encerrado."));
                    break;
                }
                thread::sleep(Duration::from_millis(80));
            }
        });
    }
}

fn pump(c: &Ctx, session: Id, rx: mpsc::Receiver<RemoteEvent>) {
    for ev in rx {
        match ev {
            RemoteEvent::PeerJoined => send_state(session),
            RemoteEvent::Data(data) => {
                if let Ok(msg) = serde_json::from_slice::<Msg>(&data) {
                    on_msg(c, session, msg);
                }
            }
            RemoteEvent::Frame => {
                if let Some(f) = link::take_frame() {
                    ui(c, move |w| {
                        let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(f.width, f.height);
                        buf.make_mut_bytes().copy_from_slice(&f.data);
                        // quadro atrasado de um acesso que já acabou não fica na memória da tela
                        if LIVE.lock().unwrap().as_ref().is_none_or(|l| l.session != session) {
                            return;
                        }
                        let r = w.global::<Remote>();
                        r.set_frame(slint::Image::from_rgba8(buf));
                        r.set_has_frame(true);
                        FRAMES.fetch_add(1, Ordering::Relaxed);
                    });
                }
            }
            RemoteEvent::Closed(why) => {
                if LIVE.lock().unwrap().as_ref().is_some_and(|l| l.session == session) {
                    let why = why.map(|w| format!("Acesso remoto encerrado: {w}.")).unwrap_or_else(|| "Acesso remoto encerrado.".into());
                    end(c, Some(&why));
                }
                break;
            }
        }
    }
}

fn send(live: &Live, msg: &Msg) {
    if let Ok(data) = serde_json::to_vec(msg) {
        // posição do mouse pode se perder: a próxima já corrige
        live.handle.send(data, !matches!(msg, Msg::Move { .. }));
    }
}

fn send_state(session: Id) {
    let live = LIVE.lock().unwrap();
    let Some(l) = live.as_ref().filter(|l| l.session == session) else { return };
    let Some(h) = &l.host else { return };
    // sem a permissão de trocar, quem controla nem vê o botão
    let screens = if h.perms.screen { h.screens.iter().map(|s| s.title.clone()).collect() } else { Vec::new() };
    let paused = h.paused || inject::owner_busy();
    send(l, &Msg::State { clip: h.perms.clip, paused, screens, screen: h.screen });
}

fn on_msg(c: &Ctx, session: Id, msg: Msg) {
    let mut live = LIVE.lock().unwrap();
    let Some(l) = live.as_mut().filter(|l| l.session == session) else { return };
    if let Msg::Clip(text) = msg {
        if l.clip && text.len() <= CLIP_MAX && text != l.last_clip {
            l.last_clip = text.clone();
            if let Ok(mut cb) = arboard::Clipboard::new() {
                let _ = cb.set_text(text);
            }
        }
        return;
    }
    let rect = l.handle.rect();
    let Some(h) = l.host.as_mut() else {
        // sou quem controla: só o estado interessa
        if let Msg::State { clip, paused, screens, screen } = msg {
            l.clip = clip;
            drop(live);
            ui(c, move |w| {
                let r = w.global::<Remote>();
                r.set_paused(paused);
                r.set_screens(model(screens.into_iter().map(SharedString::from).collect()));
                r.set_screen(screen as i32);
            });
        }
        return;
    };
    // trocar de tela não é mexer no PC: vale mesmo com o dono usando o mouse
    if let Msg::Screen(i) = msg {
        if h.perms.screen && !h.paused {
            drop(live);
            switch_screen(c, session, Some(i));
        }
        return;
    }
    // pausado, ou o dono do PC está usando: nada do outro lado entra
    if h.paused || inject::owner_busy() {
        h.held.release_all();
        return;
    }
    match msg {
        Msg::Move { x, y } if h.perms.mouse => inject::mouse_to(rect, x, y),
        Msg::Button { x, y, button, down } if h.perms.mouse => {
            inject::mouse_to(rect, x, y);
            h.held.button(button, down);
        }
        Msg::Wheel { dx, dy } if h.perms.mouse => inject::wheel(dx, dy),
        Msg::Rel { dx, dy } if h.perms.mouse => inject::mouse_by(dx, dy),
        Msg::Click { button, down } if h.perms.mouse => h.held.button(button, down),
        Msg::Key { scan, extended, down } if h.perms.keys => h.held.key(scan, extended, down),
        Msg::ReleaseAll => h.held.release_all(),
        _ => {}
    }
}

/// Passa a mostrar a tela `to` (`None` = a próxima) e avisa os dois lados.
fn switch_screen(c: &Ctx, session: Id, to: Option<usize>) {
    let (now, count) = {
        let mut live = LIVE.lock().unwrap();
        let Some(l) = live.as_mut().filter(|l| l.session == session) else { return };
        let Some(h) = l.host.as_mut() else { return };
        let count = h.screens.len();
        let i = to.unwrap_or((h.screen + 1) % count.max(1));
        if i >= count || i == h.screen {
            return;
        }
        h.screen = i;
        h.held.release_all();
        l.handle.screen(h.screens[i].id);
        (i, count)
    };
    send_state(session);
    ui(c, move |_| {
        BANNER.with(|slot| {
            if let Some(b) = slot.borrow().as_ref() {
                b.set_screen_label(screen_label(now, count).into());
            }
        });
    });
}

fn screen_label(i: usize, count: usize) -> String {
    if count > 1 { format!("Tela {} de {count}", i + 1) } else { String::new() }
}

/// No PC controlado: quando o dono mexe, solta o que o outro apertava e avisa que está pausado.
fn watch_owner(session: Id, stop: &AtomicBool) {
    inject::watch_owner(stop, |busy| {
        if busy {
            if let Some(h) = LIVE.lock().unwrap().as_mut().filter(|l| l.session == session).and_then(|l| l.host.as_mut()) {
                h.held.release_all();
            }
        }
        send_state(session);
    });
}

fn clipboard_text() -> Option<String> {
    arboard::Clipboard::new().ok()?.get_text().ok()
}

fn watch_clipboard(session: Id, stop: &AtomicBool) {
    while !stop.load(Ordering::SeqCst) {
        thread::sleep(Duration::from_millis(600));
        let wanted = LIVE.lock().unwrap().as_ref().is_some_and(|l| l.session == session && l.clip && l.host.as_ref().is_none_or(|h| !h.paused));
        if !wanted {
            continue;
        }
        let Some(text) = clipboard_text() else { continue };
        let mut live = LIVE.lock().unwrap();
        let Some(l) = live.as_mut().filter(|l| l.session == session) else { break };
        if text != l.last_clip && text.len() <= CLIP_MAX {
            l.last_clip = text.clone();
            send(l, &Msg::Clip(text));
        }
    }
}

/// Encerra o acesso em andamento (dos dois lados).
fn end(c: &Ctx, why: Option<&str>) {
    let Some(mut live) = LIVE.lock().unwrap().take() else { return };
    live.stop.store(true, Ordering::SeqCst);
    if let Some(h) = live.host.as_mut() {
        h.held.release_all();
    }
    let session = live.session;
    drop(live);
    if let Some(api) = c.api() {
        thread::spawn(move || api.remote_end(session));
    }
    if let Some(why) = why {
        c.toast(false, why.to_string());
    }
    ui(c, |w| {
        hide_banner();
        let r = w.global::<Remote>();
        set_game(w, false);
        set_fullscreen(w, false);
        r.set_viewing(false);
        r.set_fps(0);
        r.set_has_frame(false);
        r.set_frame(slint::Image::default());
    });
}

/// O servidor avisou que o acesso (ou o pedido) acabou.
pub(crate) fn ended(c: &Ctx, session: Id) {
    let dropped = {
        let mut flow = FLOW.lock().unwrap();
        let f = &mut *flow;
        let mut any = false;
        for slot in [&mut f.asking, &mut f.giving, &mut f.waiting, &mut f.typing] {
            any |= slot.take_if(|s| s.0 == session).is_some();
        }
        any
    };
    if dropped {
        let c2 = c.clone();
        ui(c, move |w| {
            let r = w.global::<Remote>();
            // senha a caminho: quem avisa é a resposta dela, com o motivo
            let sending = r.get_busy();
            clear_flow(&r);
            if !sending {
                c2.toast(false, "O pedido de acesso remoto foi cancelado.");
            }
        });
    }
    if LIVE.lock().unwrap().as_ref().is_some_and(|l| l.session == session) {
        end(c, Some("Acesso remoto encerrado."));
    }
}

/// Quem controla: manda um comando, se houver acesso aberto.
fn command(msg: Msg) {
    let live = LIVE.lock().unwrap();
    if let Some(l) = live.as_ref().filter(|l| l.host.is_none()) {
        send(l, &msg);
    }
}

/// Teclado da janela principal enquanto controlo outro PC. `true` = a tecla foi para lá.
pub(crate) fn window_event(w: &MainWindow, event: &WindowEvent) -> bool {
    if !w.global::<Remote>().get_viewing() {
        return false;
    }
    match event {
        WindowEvent::KeyboardInput { event, is_synthetic, .. } => {
            // as "sintéticas" são o Windows repondo o estado ao voltar o foco
            if !is_synthetic {
                if let Some(code) = event.physical_key.to_scancode() {
                    if code == SCAN_J && key_down(0x11) && key_down(0x12) {
                        if event.state == ElementState::Pressed && !event.repeat {
                            let weak = w.as_weak();
                            Timer::single_shot(Duration::ZERO, move || {
                                if let Some(w) = weak.upgrade() {
                                    let on = !w.global::<Remote>().get_game();
                                    set_game(&w, on);
                                }
                            });
                        }
                        return true;
                    }
                    command(Msg::Key { scan: (code & 0xFF) as u16, extended: code & 0xFF00 == 0xE000, down: event.state == ElementState::Pressed });
                }
            }
            true
        }
        WindowEvent::Focused(false) => {
            set_game(w, false);
            command(Msg::ReleaseAll);
            false
        }
        _ => false,
    }
}

/// Tela cheia de verdade: maximizada, a janela sem moldura não cobre a barra de tarefas; solta antes.
fn set_fullscreen(w: &MainWindow, on: bool) {
    let r = w.global::<Remote>();
    if r.get_fullscreen() == on {
        return;
    }
    let window = w.window();
    if on {
        let maximized = window.is_maximized();
        WAS_MAXIMIZED.store(maximized, Ordering::SeqCst);
        if maximized {
            win::unmaximize_now(window);
        }
    }
    r.set_fullscreen(on);
    window.set_fullscreen(on);
    if !on && WAS_MAXIMIZED.load(Ordering::SeqCst) {
        window.set_maximized(true);
    }
}

/// Modo jogo: o meu ponteiro fica preso no meio da janela e só o movimento vai para o outro PC.
fn set_game(w: &MainWindow, on: bool) {
    let r = w.global::<Remote>();
    if r.get_game() == on {
        return;
    }
    if on {
        if !r.get_viewing() || !r.get_has_frame() {
            return;
        }
        let center = w.window().with_winit_window(|ww| {
            let (p, s) = (ww.inner_position().ok()?, ww.inner_size());
            Some((p.x + s.width as i32 / 2, p.y + s.height as i32 / 2))
        });
        let Some(Some(center)) = center else { return };
        let stop = Arc::new(AtomicBool::new(false));
        *GRAB.lock().unwrap() = Some(stop.clone());
        thread::spawn(move || grab_mouse(center, &stop));
    } else if let Some(stop) = GRAB.lock().unwrap().take() {
        stop.store(true, Ordering::SeqCst);
    }
    r.set_game(on);
    command(Msg::ReleaseAll);
}

fn grab_mouse((cx, cy): (i32, i32), stop: &AtomicBool) {
    let fence = RECT { left: cx - 100, top: cy - 100, right: cx + 100, bottom: cy + 100 };
    unsafe {
        timeBeginPeriod(1);
        SetCursorPos(cx, cy);
        ClipCursor(&fence);
        let mut at = POINT { x: 0, y: 0 };
        while !stop.load(Ordering::SeqCst) {
            if GetCursorPos(&mut at) != 0 && (at.x, at.y) != (cx, cy) {
                command(Msg::Rel { dx: at.x - cx, dy: at.y - cy });
                SetCursorPos(cx, cy);
            }
            thread::sleep(Duration::from_millis(4));
        }
        ClipCursor(std::ptr::null());
        timeEndPeriod(1);
    }
}

fn show_banner(c: &Ctx, who: &str, screens: usize) {
    BANNER.with(|slot| {
        let mut slot = slot.borrow_mut();
        if slot.is_none() {
            let Ok(b) = RemoteBanner::new() else { return };
            let c2 = c.clone();
            b.on_stop(move || end(&c2, Some("Acesso remoto encerrado.")));
            let weak = b.as_weak();
            b.on_pause(move || {
                let Some(b) = weak.upgrade() else { return };
                let session = {
                    let mut live = LIVE.lock().unwrap();
                    let Some(l) = live.as_mut() else { return };
                    let Some(h) = l.host.as_mut() else { return };
                    h.paused = !h.paused;
                    h.held.release_all();
                    b.set_paused(h.paused);
                    l.session
                };
                send_state(session);
            });
            let c2 = c.clone();
            b.on_next_screen(move || {
                let session = LIVE.lock().unwrap().as_ref().map(|l| l.session);
                if let Some(session) = session {
                    switch_screen(&c2, session, None);
                }
            });
            *slot = Some(b);
        }
        let Some(b) = slot.as_ref() else { return };
        b.set_who(who.into());
        b.set_paused(false);
        b.set_screen_label(screen_label(0, screens).into());
        if b.show().is_ok() {
            place_banner(b);
            // o tamanho só fecha depois do layout
            let weak = b.as_weak();
            Timer::single_shot(Duration::from_millis(150), move || {
                if let Some(b) = weak.upgrade() {
                    place_banner(&b);
                }
            });
        }
    });
}

/// No alto e no meio, sempre por cima, sem botão na barra de tarefas e sem roubar o foco.
fn place_banner(b: &RemoteBanner) {
    b.window().with_winit_window(|ww| {
        ww.set_skip_taskbar(true);
        if let Some(m) = ww.primary_monitor().or_else(|| ww.current_monitor()) {
            let x = m.position().x + (m.size().width as i32 - ww.outer_size().width as i32) / 2;
            ww.set_outer_position(PhysicalPosition::new(x, m.position().y + (8.0 * ww.scale_factor()) as i32));
        }
        if let Ok(h) = ww.window_handle() {
            if let RawWindowHandle::Win32(w) = h.as_raw() {
                let hwnd = w.hwnd.get() as *mut core::ffi::c_void;
                unsafe {
                    let ex = GetWindowLongPtrW(hwnd, GWL_EXSTYLE);
                    SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex | (WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW) as isize);
                    SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
                }
            }
        }
    });
}

fn hide_banner() {
    BANNER.with(|slot| {
        if let Some(b) = slot.borrow().as_ref() {
            let _ = b.hide();
        }
    });
}

/// Uma vez por segundo: tempo do acesso, pedidos que caducaram e o aviso no topo.
fn tick(c: &Ctx, w: &MainWindow) {
    let r = w.global::<Remote>();
    let gone = {
        let mut flow = FLOW.lock().unwrap();
        let f = &mut *flow;
        let found = [(&mut f.asking, ASK_WAIT), (&mut f.giving, PIN_WAIT), (&mut f.waiting, ASK_WAIT), (&mut f.typing, PIN_WAIT)]
            .into_iter()
            .find_map(|(slot, limit)| slot.take_if(|s| s.2.elapsed() > limit));
        found
    };
    if let Some((session, name, _)) = gone {
        clear_flow(&r);
        c.toast(false, format!("O pedido de acesso remoto com {name} venceu."));
        if let Some(api) = c.api() {
            thread::spawn(move || api.remote_end(session));
        }
    }
    let hosting = {
        let live = LIVE.lock().unwrap();
        if let Some(l) = live.as_ref().filter(|l| l.host.is_none()) {
            r.set_elapsed(clock(l.since.elapsed().as_secs()).into());
            // chamado uma vez por segundo: o que chegou desde a última é a taxa
            r.set_fps(FRAMES.swap(0, Ordering::Relaxed) as i32);
        }
        live.as_ref().is_some_and(|l| l.host.is_some())
    };
    if hosting {
        BANNER.with(|slot| {
            if let Some(b) = slot.borrow().as_ref() {
                place_banner(b);
            }
        });
    }
}

pub(crate) fn wire(window: &MainWindow, ctx: &Ctx) {
    let r = window.global::<Remote>();
    r.set_elevated(inject::elevated());
    if REOPEN.swap(false, Ordering::SeqCst) {
        r.set_p_admin(r.get_elevated());
    }
    {
        let weak = window.as_weak();
        r.on_ask(move |username, name| {
            let Some(w) = weak.upgrade() else { return };
            let r = w.global::<Remote>();
            r.set_msg(SharedString::new());
            r.set_confirm_user(username);
            r.set_confirm(name);
        });
    }
    {
        let c = ctx.clone();
        r.on_request(move |username| request(&c, username.to_string()));
    }
    {
        let c = ctx.clone();
        r.on_cancel_request(move || cancel_request(&c));
    }
    {
        let c = ctx.clone();
        r.on_cancel_pin(move || cancel_pin(&c));
    }
    {
        let weak = window.as_weak();
        r.on_pin_typed(move |text| {
            let Some(w) = weak.upgrade() else { return };
            set_digits(&w.global::<Remote>(), &text.chars().filter(char::is_ascii_digit).take(4).collect::<String>());
        });
    }
    {
        let c = ctx.clone();
        let weak = window.as_weak();
        r.on_submit_pin(move || {
            let Some(w) = weak.upgrade() else { return };
            submit_pin(&c, w.global::<Remote>().get_pin().to_string());
        });
    }
    {
        let weak = window.as_weak();
        r.on_admin_toggled(move |on| {
            let Some(w) = weak.upgrade() else { return };
            let r = w.global::<Remote>();
            if !on || r.get_elevated() {
                return;
            }
            // o Novinho reabre: o pedido em andamento cai junto com a conexão
            if inject::relaunch_elevated() {
                quit::close(&w);
            } else {
                r.set_p_admin(false);
                r.set_msg("Sem a confirmação do Windows, fica sem administrador.".into());
            }
        });
    }
    {
        let c = ctx.clone();
        let weak = window.as_weak();
        r.on_answer(move |allow| {
            if let Some(w) = weak.upgrade() {
                answer(&c, &w, allow);
            }
        });
    }
    {
        let c = ctx.clone();
        r.on_end(move || end(&c, None));
    }
    r.on_pick_screen(|i| command(Msg::Screen(i.max(0) as usize)));
    {
        let weak = window.as_weak();
        r.on_toggle_fullscreen(move || {
            let Some(w) = weak.upgrade() else { return };
            let on = !w.global::<Remote>().get_fullscreen();
            set_fullscreen(&w, on);
        });
    }
    {
        let weak = window.as_weak();
        r.on_toggle_game(move || {
            let Some(w) = weak.upgrade() else { return };
            let on = !w.global::<Remote>().get_game();
            set_game(&w, on);
        });
    }
    {
        // no modo jogo o ponteiro está preso: a posição não vale e o clique não move
        let weak = window.as_weak();
        r.on_pointer(move |x, y| {
            if weak.upgrade().is_some_and(|w| !w.global::<Remote>().get_game()) {
                command(Msg::Move { x, y });
            }
        });
        let weak = window.as_weak();
        r.on_button(move |x, y, button, down| {
            let button = button.clamp(0, 2) as u8;
            let game = weak.upgrade().is_some_and(|w| w.global::<Remote>().get_game());
            command(if game { Msg::Click { button, down } } else { Msg::Button { x, y, button, down } });
        });
    }
    // o Slint dá 60 px por dente da roda; o Windows conta 120. Na horizontal o sinal é o contrário.
    r.on_wheel(|dx, dy| command(Msg::Wheel { dx: (-dx * 2.0) as i32, dy: (dy * 2.0) as i32 }));
    {
        let c = ctx.clone();
        r.on_set_access(move |username, allowed| {
            let Some(api) = c.api() else { return };
            let c = c.clone();
            let username = username.to_string();
            thread::spawn(move || match api.set_remote_access(&username, allowed) {
                Ok(()) => ui(&c, move |w| w.global::<crate::UserCard>().set_remote_allowed(allowed)),
                Err(e) => c.toast(false, e),
            });
        });
    }
    let t = Box::leak(Box::new(Timer::default()));
    let (c, weak) = (ctx.clone(), window.as_weak());
    t.start(TimerMode::Repeated, Duration::from_secs(1), move || {
        if let Some(w) = weak.upgrade() {
            tick(&c, &w);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn textos_do_acesso() {
        assert_eq!(digits4("46"), ["4", "6", "", ""].map(SharedString::from));
        assert_eq!(digits4("4a6829"), ["4", "6", "8", "2"].map(SharedString::from));
        assert_eq!(clock(252), "04:12");
        assert_eq!(clock(3601), "1:00:01");
    }

    #[test]
    fn comando_vai_e_volta() {
        let m = Msg::Key { scan: 0x1D, extended: true, down: true };
        assert_eq!(serde_json::from_slice::<Msg>(&serde_json::to_vec(&m).unwrap()).unwrap(), m);
    }
}
