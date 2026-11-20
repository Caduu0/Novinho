// Evita o console no Windows em release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

use novinho_client_core::{
    clear_session, load_session, save_session, spawn_gateway, Api, GatewayMsg, SavedSession,
};
use novinho_client_voice::{VoiceCmd, VoiceEvent, VoiceHandle};
use novinho_proto::{Channel, ChannelKind, Event, Guild, Id, Message, User};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

slint::include_modules!();

const DEFAULT_SERVER: &str = "https://novinho.caduu.com.br";

#[derive(Default)]
struct State {
    api: Option<Api>,
    user: Option<User>,
    guilds: Vec<Guild>,
    channels: Vec<Channel>,
    messages: Vec<Message>,
    cur_guild: Id,
    cur_channel: Id,
}

type Shared = Arc<Mutex<State>>;

#[derive(Clone)]
struct Ctx {
    ui: Weak<MainWindow>,
    st: Shared,
    /// Incrementa a cada login/logout; threads antigas percebem e saem.
    generation: Arc<AtomicU64>,
    /// Criado só na primeira entrada em voz, para não gastar nada com a voz ociosa.
    voice: Arc<Mutex<Option<VoiceHandle>>>,
}

fn hhmm(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%H:%M").to_string())
        .unwrap_or_default()
}

impl Ctx {
    /// Cria o motor de voz na primeira vez e liga seus eventos à UI.
    fn voice(&self) -> VoiceHandle {
        let mut slot = self.voice.lock().unwrap();
        if let Some(v) = slot.as_ref() {
            return v.clone();
        }
        let (tx, rx) = mpsc::channel();
        let handle = novinho_client_voice::spawn(tx);
        let ui = self.ui.clone();
        thread::spawn(move || {
            for ev in rx {
                match ev {
                    VoiceEvent::Joined => {
                        let _ = ui.upgrade_in_event_loop(|w| w.set_in_voice(true));
                    }
                    VoiceEvent::Left => {
                        let _ = ui.upgrade_in_event_loop(|w| {
                            w.set_in_voice(false);
                            w.set_peers(ModelRc::new(VecModel::from(Vec::<PeerItem>::new())));
                        });
                    }
                    VoiceEvent::Peers(p) => {
                        let _ = ui.upgrade_in_event_loop(move |w| {
                            w.set_peers(ModelRc::new(VecModel::from(
                                p.into_iter()
                                    .map(|x| PeerItem { name: x.name.into(), speaking: x.speaking })
                                    .collect::<Vec<_>>(),
                            )));
                        });
                    }
                    VoiceEvent::MicReady => {}
                    VoiceEvent::Error(e) => {
                        let _ = ui.upgrade_in_event_loop(move |w| {
                            w.set_status(e.into());
                            w.set_in_voice(false);
                        });
                    }
                }
            }
        });
        *slot = Some(handle.clone());
        handle
    }

    fn voice_send(&self, cmd: VoiceCmd) {
        if let Some(v) = self.voice.lock().unwrap().as_ref() {
            v.send(cmd);
        }
    }

    fn api(&self) -> Option<Api> {
        self.st.lock().unwrap().api.clone()
    }

    fn set_error(&self, e: impl Into<String>) {
        let e = e.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            w.set_error(e.into());
            w.set_busy(false);
        });
    }

    fn set_status(&self, s: impl Into<String>) {
        let s = s.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| w.set_status(s.into()));
    }

    /// Copia o estado para a UI (modelos são montados na thread da UI).
    fn push_sidebar(&self) {
        let (user, guilds, channels, cg, cc) = {
            let s = self.st.lock().unwrap();
            (
                s.user.clone(),
                s.guilds.clone(),
                s.channels.clone(),
                s.cur_guild,
                s.cur_channel,
            )
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let gname = guilds.iter().find(|g| g.id == cg).map(|g| g.name.clone()).unwrap_or_default();
            let cname = channels.iter().find(|c| c.id == cc).map(|c| c.name.clone()).unwrap_or_default();
            // Dono e admin podem gerar convite de conta.
            w.set_is_admin(user.as_ref().is_some_and(|u| u.role.can_invite_accounts()));
            w.set_username(user.map(|u| u.username).unwrap_or_default().into());
            w.set_guilds(ModelRc::new(VecModel::from(
                guilds
                    .iter()
                    .map(|g| GuildItem { id: g.id.to_string().into(), name: g.name.clone().into() })
                    .collect::<Vec<_>>(),
            )));
            w.set_channels(ModelRc::new(VecModel::from(
                channels
                    .iter()
                    .map(|c| ChannelItem {
                        id: c.id.to_string().into(),
                        name: c.name.clone().into(),
                        voice: c.kind == ChannelKind::Voice,
                    })
                    .collect::<Vec<_>>(),
            )));
            w.set_current_guild(if cg != 0 { cg.to_string().into() } else { SharedString::new() });
            w.set_current_channel(if cc != 0 { cc.to_string().into() } else { SharedString::new() });
            w.set_guild_name(gname.into());
            w.set_channel_name(cname.into());
        });
    }

    fn push_messages(&self) {
        let msgs = self.st.lock().unwrap().messages.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            w.set_messages(ModelRc::new(VecModel::from(
                msgs.iter()
                    .map(|m| MessageItem {
                        author: m.author.display_name.clone().into(),
                        text: m.content.clone().into(),
                        time: hhmm(m.created_at).into(),
                    })
                    .collect::<Vec<_>>(),
            )));
        });
    }

    fn load_channel(&self, channel: Id) {
        let Some(api) = self.api() else { return };
        match api.messages(channel) {
            Ok(m) => {
                {
                    let mut s = self.st.lock().unwrap();
                    s.cur_channel = channel;
                    s.messages = m;
                }
                self.push_sidebar();
                self.push_messages();
            }
            Err(e) => self.set_status(e),
        }
    }

    fn load_guild(&self, guild: Id) {
        let Some(api) = self.api() else { return };
        match api.channels(guild) {
            Ok(ch) => {
                let first_text = ch.iter().find(|c| c.kind == ChannelKind::Text).map(|c| c.id);
                {
                    let mut s = self.st.lock().unwrap();
                    s.cur_guild = guild;
                    s.channels = ch;
                    s.cur_channel = 0;
                    s.messages.clear();
                }
                self.push_sidebar();
                self.push_messages();
                if let Some(c) = first_text {
                    self.load_channel(c);
                }
            }
            Err(e) => self.set_status(e),
        }
    }

    /// Recarrega servidores e mantém a seleção atual quando possível.
    fn reload_all(&self, prefer_guild: Option<Id>) {
        let Some(api) = self.api() else { return };
        match api.guilds() {
            Ok(gs) => {
                let cur = prefer_guild.unwrap_or_else(|| self.st.lock().unwrap().cur_guild);
                let target = gs.iter().find(|g| g.id == cur).or(gs.first()).map(|g| g.id);
                self.st.lock().unwrap().guilds = gs;
                self.push_sidebar();
                if let Some(g) = target {
                    self.load_guild(g);
                }
                self.set_status("");
            }
            Err(e) => self.set_status(e),
        }
    }

    /// Entra no app: UI principal + gateway + bomba de eventos.
    fn enter(&self, api: Api, user: User) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut s = self.st.lock().unwrap();
            *s = State::default();
            s.api = Some(api.clone());
            s.user = Some(user);
        }
        let _ = self.ui.upgrade_in_event_loop(|w| {
            w.set_logged_in(true);
            w.set_busy(false);
            w.set_error("".into());
        });

        let (tx, rx) = mpsc::channel();
        spawn_gateway(&api.base, api.token.as_deref().unwrap_or(""), tx);
        let ctx = self.clone();
        thread::spawn(move || {
            ctx.reload_all(None);
            loop {
                if ctx.generation.load(Ordering::SeqCst) != gen {
                    return; // logout: descarta rx, a thread do gateway encerra sozinha
                }
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(GatewayMsg::Event(ev)) => ctx.on_event(ev),
                    Ok(GatewayMsg::Disconnected) => {
                        ctx.set_status("Reconectando…");
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {}
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    }

    fn on_event(&self, ev: Event) {
        match ev {
            // Ready chega a cada (re)conexão: ressincroniza o que pode ter se perdido.
            Event::Ready { .. } => self.reload_all(None),
            Event::MessageCreate(m) => {
                let show = {
                    let mut s = self.st.lock().unwrap();
                    if m.channel_id == s.cur_channel && !s.messages.iter().any(|x| x.id == m.id) {
                        s.messages.push(m);
                        true
                    } else {
                        false
                    }
                };
                if show {
                    self.push_messages();
                }
            }
            Event::ChannelCreate(c) => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    if c.guild_id == s.cur_guild && !s.channels.iter().any(|x| x.id == c.id) {
                        s.channels.push(c);
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.push_sidebar();
                }
            }
            _ => {} // presença, voz e categorias: tratados na tela nova (Task 8)
        }
    }
}

mod win;

fn main() -> Result<(), slint::PlatformError> {
    // Renderer por software: desenha na CPU, sem disputar a GPU com o jogo.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;

    let window = MainWindow::new()?;
    {
        let w = window.as_weak();
        window.on_drag_window(move || { if let Some(w) = w.upgrade() { win::begin_drag(w.window()); } });
        let w = window.as_weak();
        window.on_resize_window(move |e| { if let Some(w) = w.upgrade() { win::begin_resize(w.window(), e); } });
        let w = window.as_weak();
        window.on_minimize(move || { if let Some(w) = w.upgrade() { win::minimize(w.window()); } });
        let w = window.as_weak();
        window.on_toggle_maximize(move || {
            if let Some(w) = w.upgrade() {
                win::toggle_maximize(w.window());
            }
        });
        let w = window.as_weak();
        window.on_close_window(move || { if let Some(w) = w.upgrade() { let _ = w.hide(); } });
    }
    let ctx = Ctx {
        ui: window.as_weak(),
        st: Arc::new(Mutex::new(State::default())),
        generation: Arc::new(AtomicU64::new(0)),
        voice: Arc::new(Mutex::new(None)),
    };

    // Sessão salva: tenta entrar direto.
    if let Some(saved) = load_session() {
        window.set_server_url(saved.server.clone().into());
        window.set_busy(true);
        let c = ctx.clone();
        thread::spawn(move || {
            let api = Api::new(&saved.server, Some(saved.token));
            match api.me() {
                Ok(user) => c.enter(api, user),
                Err(_) => {
                    clear_session();
                    c.set_error("");
                }
            }
        });
    } else {
        window.set_server_url(DEFAULT_SERVER.into());
    }

    {
        let c = ctx.clone();
        window.on_submit_auth(move |server, user, pass, invite, register| {
            let c = c.clone();
            let (server, user, pass, invite) =
                (server.to_string(), user.to_string(), pass.to_string(), invite.to_string());
            let _ = c.ui.upgrade_in_event_loop(|w| {
                w.set_busy(true);
                w.set_error("".into());
            });
            thread::spawn(move || {
                let mut api = Api::new(&server, None);
                let r = if register {
                    api.register(&user, &pass, &invite)
                } else {
                    api.login(&user, &pass)
                };
                match r {
                    Ok(auth) => {
                        save_session(&SavedSession { server: api.base.clone(), token: auth.token });
                        c.enter(api, auth.user);
                    }
                    Err(e) => c.set_error(e),
                }
            });
        });
    }

    {
        let c = ctx.clone();
        window.on_select_guild(move |id| {
            if let Ok(id) = id.parse::<Id>() {
                let c = c.clone();
                thread::spawn(move || c.load_guild(id));
            }
        });
    }
    {
        let c = ctx.clone();
        window.on_select_channel(move |id| {
            let Ok(id) = id.parse::<Id>() else { return };
            let voice_name = c
                .st
                .lock()
                .unwrap()
                .channels
                .iter()
                .find(|ch| ch.id == id && ch.kind == ChannelKind::Voice)
                .map(|ch| ch.name.clone());
            if let Some(name) = voice_name {
                c.set_status("");
                let c = c.clone();
                thread::spawn(move || {
                    let Some(api) = c.api() else { return };
                    match api.voice_token(id) {
                        Ok(t) => {
                            let n = name.clone();
                            let _ = c.ui.upgrade_in_event_loop(move |w| w.set_voice_channel_name(n.into()));
                            c.voice().send(VoiceCmd::Join { url: t.url, token: t.token });
                        }
                        Err(e) => c.set_status(e),
                    }
                });
                return;
            }
            c.set_status("");
            let c = c.clone();
            thread::spawn(move || c.load_channel(id));
        });
    }
    {
        let c = ctx.clone();
        window.on_send_message(move |text| {
            let text = text.trim().to_string();
            let channel = c.st.lock().unwrap().cur_channel;
            if text.is_empty() || channel == 0 {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.send_message(channel, &text) {
                    Ok(m) => c.on_event(Event::MessageCreate(m)),
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_create_guild(move |name| {
            let name = name.trim().to_string();
            if name.is_empty() {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.create_guild(&name) {
                    Ok(g) => c.reload_all(Some(g.id)),
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_create_invite(move || {
            let guild = c.st.lock().unwrap().cur_guild;
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.create_guild_invite(guild) {
                    Ok(i) => {
                        let _ = c.ui.upgrade_in_event_loop(move |w| w.set_invite_code(i.code.into()));
                    }
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_create_account_invite(move || {
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.create_account_invite() {
                    Ok(i) => {
                        let _ = c.ui.upgrade_in_event_loop(move |w| w.set_invite_code(i.code.into()));
                    }
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_join_invite(move |code| {
            let code = code.trim().to_string();
            if code.is_empty() {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.join_invite(&code) {
                    Ok(g) => c.reload_all(Some(g.id)),
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_set_muted(move |m| c.voice_send(VoiceCmd::SetMuted(m)));
        let c = ctx.clone();
        window.on_set_deafened(move |d| c.voice_send(VoiceCmd::SetDeafened(d)));
        let c = ctx.clone();
        window.on_set_ptt(move |p| c.voice_send(VoiceCmd::SetPtt(p)));
        let c = ctx.clone();
        window.on_leave_voice(move || c.voice_send(VoiceCmd::Leave));
    }
    {
        let c = ctx.clone();
        window.on_logout(move || {
            c.voice_send(VoiceCmd::Leave);
            c.generation.fetch_add(1, Ordering::SeqCst);
            clear_session();
            *c.st.lock().unwrap() = State::default();
            if let Some(w) = c.ui.upgrade() {
                w.set_logged_in(false);
                w.set_status("".into());
                w.set_invite_code("".into());
            }
        });
    }

    window.run()
}
