// Evita o console no Windows em release.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    collections::HashSet,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc, Arc, Mutex,
    },
    thread,
    time::Duration,
};

use novinho_client_core::{
    clear_session,
    invite::{invite_link, parse_invite_link},
    load_session,
    prefs::{load_prefs, save_prefs, Prefs},
    save_session, spawn_gateway,
    view::{avatar_color, group_members, initials},
    Api, GatewayMsg, SavedSession,
};
use novinho_client_voice::{keys, VoiceCmd, VoiceEvent, VoiceHandle};
use novinho_proto::{
    AuditEntry, Category, Channel, ChannelKind, Event, Guild, Id, MemberInfo, Message, Role, User,
    VoiceState,
};
use slint::{ComponentHandle, ModelRc, SharedString, VecModel, Weak};

mod ipc;
mod win;

slint::include_modules!();

const DEFAULT_SERVER: &str = "https://novinho.caduu.com.br";

#[derive(Default)]
struct State {
    api: Option<Api>,
    user: Option<User>,
    guilds: Vec<Guild>,
    categories: Vec<Category>,
    channels: Vec<Channel>,
    members: Vec<MemberInfo>,
    voice_states: Vec<VoiceState>,
    /// Nomes de quem está falando agora (vindo do LiveKit).
    speaking: HashSet<String>,
    /// Categorias recolhidas (0 = "sem categoria").
    collapsed: HashSet<Id>,
    messages: Vec<Message>,
    /// Logs já carregados no painel admin (mais novo primeiro).
    admin_logs: Vec<AuditEntry>,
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
    /// Código de convite recebido por link, esperando login para mostrar o modal.
    pending: Arc<Mutex<Option<String>>>,
    /// Código do convite que o modal "Aceitar convite" está mostrando agora.
    offered: Arc<Mutex<Option<String>>>,
    /// Preferências locais (push-to-talk e sua tecla).
    prefs: Arc<Mutex<Prefs>>,
}

fn rgb(c: u32) -> slint::Color {
    slint::Color::from_rgb_u8((c >> 16) as u8, (c >> 8) as u8, c as u8)
}

fn id_text(id: Id) -> SharedString {
    if id != 0 { id.to_string().into() } else { SharedString::new() }
}

fn hhmm(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%H:%M").to_string())
        .unwrap_or_default()
}

fn model<T: Clone + 'static>(v: Vec<T>) -> ModelRc<T> {
    ModelRc::new(VecModel::from(v))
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
        let me = self.clone();
        thread::spawn(move || {
            for ev in rx {
                match ev {
                    VoiceEvent::Joined => {
                        let me2 = me.clone();
                        let _ = me.ui.upgrade_in_event_loop(move |w| {
                            w.set_in_voice(true);
                            // Aplica o que o usuário já tinha marcado no rodapé.
                            me2.voice_send(VoiceCmd::SetMuted(w.get_muted()));
                            me2.voice_send(VoiceCmd::SetDeafened(w.get_deafened()));
                            me2.voice_send(VoiceCmd::SetPttKey(me2.prefs.lock().unwrap().ptt_vk));
                            me2.voice_send(VoiceCmd::SetPtt(w.get_ptt()));
                        });
                    }
                    VoiceEvent::Left => {
                        let _ = me.ui.upgrade_in_event_loop(|w| w.set_in_voice(false));
                        me.clear_speaking();
                        me.tell_server_left_voice();
                    }
                    VoiceEvent::Peers(p) => {
                        let names: HashSet<String> =
                            p.into_iter().filter(|x| x.speaking).map(|x| x.name).collect();
                        me.st.lock().unwrap().speaking = names;
                        me.push_channels();
                    }
                    VoiceEvent::MicReady => {}
                    VoiceEvent::Error(e) => {
                        let _ = me.ui.upgrade_in_event_loop(move |w| {
                            w.set_status(e.into());
                            w.set_in_voice(false);
                        });
                        me.clear_speaking();
                        me.tell_server_left_voice();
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

    fn clear_speaking(&self) {
        self.st.lock().unwrap().speaking.clear();
        self.push_channels();
    }

    fn tell_server_left_voice(&self) {
        if let Some(api) = self.api() {
            thread::spawn(move || {
                let _ = api.set_voice_state(None);
            });
        }
    }

    /// Liga/desliga o push-to-talk: guarda na preferência e avisa o motor de voz.
    fn set_ptt_pref(&self, on: bool) {
        {
            let mut p = self.prefs.lock().unwrap();
            p.ptt = on;
            save_prefs(&p);
        }
        self.voice_send(VoiceCmd::SetPtt(on));
    }

    /// Link de convite recebido: traz a janela à frente e, se logado, mostra o modal.
    fn offer_invite(&self, code: String) {
        let _ = self.ui.upgrade_in_event_loop(|w| win::focus(w.window()));
        if self.api().is_some() {
            *self.pending.lock().unwrap() = Some(code);
            self.show_pending();
            return;
        }
        // Sem login: convite de CONTA abre o cadastro já preenchido; de servidor espera o login.
        let c = self.clone();
        thread::spawn(move || {
            let (tx, rx) = mpsc::channel();
            let _ = c.ui.upgrade_in_event_loop(move |w| {
                let _ = tx.send(w.get_server_url().to_string());
            });
            let base = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| DEFAULT_SERVER.into());
            match Api::new(&base, None).invite_preview(&code) {
                Ok(p) if p.kind == "account" => {
                    let _ = c.ui.upgrade_in_event_loop(move |w| {
                        w.set_register_mode(true);
                        w.set_forgot_mode(false);
                        w.set_invite_text(code.into());
                        if let Some(e) = p.email {
                            w.set_email_text(e.into());
                            w.set_email_locked(true);
                        } else {
                            w.set_email_locked(false);
                        }
                        w.set_error("".into());
                    });
                }
                _ => *c.pending.lock().unwrap() = Some(code),
            }
        });
    }

    /// Busca o preview do convite pendente e abre o modal "Aceitar convite".
    fn show_pending(&self) {
        let Some(code) = self.pending.lock().unwrap().take() else { return };
        let Some(api) = self.api() else {
            *self.pending.lock().unwrap() = Some(code);
            return;
        };
        let c = self.clone();
        thread::spawn(move || match api.invite_preview(&code) {
            Ok(p) if p.kind == "account" => {
                c.set_status("Esse link é para criar uma conta, e você já tem uma.");
            }
            Ok(p) => {
                *c.offered.lock().unwrap() = Some(code);
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    w.set_pending_name(p.guild_name.into());
                    w.set_pending_members(p.members.to_string().into());
                    w.set_modal(4);
                });
            }
            Err(_) => c.set_status("Convite inválido ou expirado."),
        });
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
            (s.user.clone(), s.guilds.clone(), s.channels.clone(), s.cur_guild, s.cur_channel)
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let gname = guilds.iter().find(|g| g.id == cg).map(|g| g.name.clone()).unwrap_or_default();
            let cname = channels.iter().find(|c| c.id == cc).map(|c| c.name.clone()).unwrap_or_default();
            if let Some(u) = &user {
                let s = w.global::<Settings>();
                // Dono e admin podem gerar convite de conta.
                s.set_is_staff(u.role.can_invite_accounts());
                s.set_username(u.username.clone().into());
                s.set_display_name(u.display_name.clone().into());
                s.set_initials(initials(&u.display_name).into());
                s.set_tint(rgb(avatar_color(u.id)));
                s.set_role_label(
                    match u.role {
                        Role::Owner => "Dono",
                        Role::Admin => "Admin",
                        Role::Member => "Membro",
                    }
                    .into(),
                );
                w.set_username(u.display_name.clone().into());
                w.set_my_initials(initials(&u.display_name).into());
                w.set_my_tint(rgb(avatar_color(u.id)));
            }
            w.set_guilds(model(
                guilds
                    .iter()
                    .map(|g| GuildItem {
                        id: g.id.to_string().into(),
                        name: g.name.clone().into(),
                        initials: initials(&g.name).into(),
                        tint: rgb(avatar_color(g.id)),
                    })
                    .collect(),
            ));
            w.set_current_guild(id_text(cg));
            w.set_current_channel(id_text(cc));
            w.set_guild_name(gname.into());
            w.set_channel_name(cname.into());
        });
    }

    /// Categorias, canais e quem está em cada canal de voz.
    fn push_channels(&self) {
        let (cats, chans, vs, speaking, collapsed) = {
            let s = self.st.lock().unwrap();
            (
                s.categories.clone(),
                s.channels.clone(),
                s.voice_states.clone(),
                s.speaking.clone(),
                s.collapsed.clone(),
            )
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let known: HashSet<Id> = cats.iter().map(|c| c.id).collect();
            let cat_of = |c: &Channel| c.category_id.filter(|id| known.contains(id)).unwrap_or(0);
            let mut items: Vec<CategoryItem> = Vec::new();
            // Canais sem categoria (dados antigos) nunca somem: ficam num grupo à parte.
            if chans.iter().any(|c| cat_of(c) == 0) {
                items.push(CategoryItem {
                    id: SharedString::new(),
                    title: "SEM CATEGORIA".into(),
                    collapsed: collapsed.contains(&0),
                });
            }
            items.extend(cats.iter().map(|c| CategoryItem {
                id: c.id.to_string().into(),
                title: c.name.to_uppercase().into(),
                collapsed: collapsed.contains(&c.id),
            }));
            w.set_categories(model(items));
            w.set_channels(model(
                chans
                    .iter()
                    .map(|c| ChannelItem {
                        id: c.id.to_string().into(),
                        name: c.name.clone().into(),
                        voice: c.kind == ChannelKind::Voice,
                        category_id: id_text(cat_of(c)),
                    })
                    .collect(),
            ));
            w.set_voice_users(model(
                vs.iter()
                    .map(|v| VoiceUserItem {
                        channel_id: v.channel_id.to_string().into(),
                        name: v.user.display_name.clone().into(),
                        initials: initials(&v.user.display_name).into(),
                        tint: rgb(avatar_color(v.user.id)),
                        speaking: speaking.contains(&v.user.display_name),
                    })
                    .collect(),
            ));
        });
    }

    fn push_members(&self) {
        let members = self.st.lock().unwrap().members.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let mut items = Vec::new();
            for g in group_members(members) {
                items.push(MemberItem {
                    header: format!("{} — {}", g.title, g.members.len()).into(),
                    name: SharedString::new(),
                    initials: SharedString::new(),
                    tint: rgb(0),
                    online: false,
                });
                for m in g.members {
                    items.push(MemberItem {
                        header: SharedString::new(),
                        name: m.user.display_name.clone().into(),
                        initials: initials(&m.user.display_name).into(),
                        tint: rgb(avatar_color(m.user.id)),
                        online: m.online,
                    });
                }
            }
            w.set_members(model(items));
        });
    }

    fn push_messages(&self) {
        let msgs = self.st.lock().unwrap().messages.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            w.set_messages(model(
                msgs.iter()
                    .map(|m| MessageItem {
                        author: m.author.display_name.clone().into(),
                        text: m.content.clone().into(),
                        time: hhmm(m.created_at).into(),
                        initials: initials(&m.author.display_name).into(),
                        tint: rgb(avatar_color(m.author.id)),
                    })
                    .collect(),
            ));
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

    fn reload_members(&self) {
        let (Some(api), guild) = (self.api(), self.st.lock().unwrap().cur_guild) else { return };
        if guild == 0 {
            return;
        }
        if let Ok(m) = api.members(guild) {
            self.st.lock().unwrap().members = m;
            self.push_members();
        }
    }

    fn load_guild(&self, guild: Id) {
        let Some(api) = self.api() else { return };
        match api.channels(guild) {
            Ok(ch) => {
                let first_text = ch.iter().find(|c| c.kind == ChannelKind::Text).map(|c| c.id);
                let cats = api.categories(guild).unwrap_or_default();
                let members = api.members(guild).unwrap_or_default();
                let vs = api.voice_states(guild).unwrap_or_default();
                {
                    let mut s = self.st.lock().unwrap();
                    s.cur_guild = guild;
                    s.channels = ch;
                    s.categories = cats;
                    s.members = members;
                    s.voice_states = vs;
                    s.cur_channel = 0;
                    s.messages.clear();
                }
                self.push_sidebar();
                self.push_channels();
                self.push_members();
                self.push_messages();
                if let Some(c) = first_text {
                    self.load_channel(c);
                }
            }
            Err(e) => self.set_status(e),
        }
    }

    /// Tela Início (sem servidor selecionado).
    fn go_home(&self) {
        {
            let mut s = self.st.lock().unwrap();
            s.cur_guild = 0;
            s.cur_channel = 0;
            s.channels.clear();
            s.categories.clear();
            s.members.clear();
            s.voice_states.clear();
            s.messages.clear();
        }
        self.push_sidebar();
        self.push_channels();
        self.push_members();
        self.push_messages();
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
    /// Busca o e-mail da conta para a página Minha conta.
    fn refresh_my_email(&self) {
        let Some(api) = self.api() else { return };
        let email = api.my_email().ok().flatten().unwrap_or_default();
        let _ = self.ui.upgrade_in_event_loop(move |w| w.global::<Settings>().set_email(email.into()));
    }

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
            ctx.refresh_my_email();
            ctx.reload_all(None);
            ctx.show_pending();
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
                    self.push_channels();
                }
            }
            Event::CategoryCreate(c) => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    if c.guild_id == s.cur_guild && !s.categories.iter().any(|x| x.id == c.id) {
                        s.categories.push(c);
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.push_channels();
                }
            }
            Event::PresenceUpdate { user_id, online } => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    match s.members.iter_mut().find(|m| m.user.id == user_id) {
                        Some(m) if m.online != online => {
                            m.online = online;
                            true
                        }
                        _ => false,
                    }
                };
                if changed {
                    self.push_members();
                }
            }
            Event::VoiceUpdate { guild_id, channel_id, user } => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    if guild_id == s.cur_guild {
                        s.voice_states.retain(|v| v.user.id != user.id);
                        if let Some(channel_id) = channel_id {
                            s.voice_states.push(VoiceState { channel_id, user });
                        }
                        true
                    } else {
                        false
                    }
                };
                if changed {
                    self.push_channels();
                }
            }
            Event::MemberJoin { guild_id, .. } => {
                if guild_id == self.st.lock().unwrap().cur_guild {
                    self.reload_members();
                }
            }
        }
    }
}

fn main() -> Result<(), slint::PlatformError> {
    // Instância única: se já há um Novinho aberto, entrega o link (se houver) a ele e sai.
    let arg = std::env::args().nth(1).unwrap_or_default();
    let Some(ipc_rx) = ipc::claim(&arg) else { return Ok(()) };
    ipc::register_protocol();
    let initial_invite = parse_invite_link(&arg);

    // Renderer por software: desenha na CPU, sem disputar a GPU com o jogo.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;

    let window = MainWindow::new()?;
    {
        let w = window.as_weak();
        window.on_drag_window(move || {
            if let Some(w) = w.upgrade() {
                win::begin_drag(w.window());
            }
        });
        let w = window.as_weak();
        window.on_resize_window(move |e| {
            if let Some(w) = w.upgrade() {
                win::begin_resize(w.window(), e);
            }
        });
        let w = window.as_weak();
        window.on_minimize(move || {
            if let Some(w) = w.upgrade() {
                win::minimize(w.window());
            }
        });
        let w = window.as_weak();
        window.on_toggle_maximize(move || {
            if let Some(w) = w.upgrade() {
                win::toggle_maximize(w.window());
            }
        });
        let w = window.as_weak();
        window.on_close_window(move || {
            if let Some(w) = w.upgrade() {
                let _ = w.hide();
            }
        });
    }
    let ctx = Ctx {
        ui: window.as_weak(),
        st: Arc::new(Mutex::new(State::default())),
        generation: Arc::new(AtomicU64::new(0)),
        voice: Arc::new(Mutex::new(None)),
        pending: Arc::new(Mutex::new(initial_invite)),
        offered: Arc::new(Mutex::new(None)),
        prefs: Arc::new(Mutex::new(load_prefs())),
    };
    {
        let p = ctx.prefs.lock().unwrap().clone();
        window.set_ptt(p.ptt);
        window.global::<Settings>().set_ptt_key_name(keys::vk_name(p.ptt_vk).into());
    }
    // Links `novinho://invite/…` abertos com o app já rodando chegam pelo pipe.
    {
        let c = ctx.clone();
        thread::spawn(move || {
            for msg in ipc_rx {
                match parse_invite_link(&msg) {
                    Some(code) => c.offer_invite(code),
                    None => {
                        let _ = c.ui.upgrade_in_event_loop(|w| win::focus(w.window()));
                    }
                }
            }
        });
    }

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
        // Aberto por um link de convite sem estar logado: convite de conta abre o cadastro.
        if let Some(code) = parse_invite_link(&arg) {
            ctx.offer_invite(code);
        }
    }

    {
        let c = ctx.clone();
        window.on_submit_auth(move |server, user, email, pass, invite, register| {
            let c = c.clone();
            let (server, user, email, pass, invite) =
                (server.to_string(), user.to_string(), email.to_string(), pass.to_string(), invite.to_string());
            let _ = c.ui.upgrade_in_event_loop(|w| {
                w.set_busy(true);
                w.set_error("".into());
            });
            thread::spawn(move || {
                let mut api = Api::new(&server, None);
                let r = if register {
                    api.register(&user, &email, &pass, &invite)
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
        window.on_forgot(move |server, email| {
            let c = c.clone();
            let (server, email) = (server.to_string(), email.trim().to_string());
            if email.is_empty() {
                c.set_error("Informe o e-mail da conta.");
                return;
            }
            let _ = c.ui.upgrade_in_event_loop(|w| {
                w.set_busy(true);
                w.set_error("".into());
                w.set_info("".into());
            });
            thread::spawn(move || {
                let r = Api::new(&server, None).forgot_password(&email);
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    w.set_busy(false);
                    match r {
                        Ok(()) => w.set_info("Se existir uma conta com esse e-mail, enviamos o link. Confira a caixa de entrada (e o spam).".into()),
                        Err(e) => w.set_error(e.into()),
                    }
                });
            });
        });
    }

    {
        let c = ctx.clone();
        window.on_select_guild(move |id| {
            let c = c.clone();
            match id.parse::<Id>() {
                Ok(id) => {
                    thread::spawn(move || c.load_guild(id));
                }
                Err(_) => c.go_home(),
            }
        });
    }
    {
        let c = ctx.clone();
        window.on_toggle_category(move |id| {
            let id = id.parse::<Id>().unwrap_or(0);
            {
                let mut s = c.st.lock().unwrap();
                if !s.collapsed.remove(&id) {
                    s.collapsed.insert(id);
                }
            }
            c.push_channels();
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
                            if let Err(e) = api.set_voice_state(Some(id)) {
                                c.set_status(e);
                            }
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
                    Ok(g) => {
                        let _ = c.ui.upgrade_in_event_loop(|w| w.set_modal(0));
                        c.reload_all(Some(g.id));
                    }
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_invite_guild(move |gid| {
            let Ok(gid) = gid.parse::<Id>() else { return };
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.create_guild_invite(gid) {
                    Ok(i) => {
                        let link = invite_link(&api.base, &i.code);
                        // Se a área de transferência falhar, o link continua visível no modal.
                        let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link.clone()));
                        let _ = c.ui.upgrade_in_event_loop(move |w| {
                            w.set_invite_title("Convidar pessoas".into());
                            w.set_invite_code(link.into());
                            w.set_modal(2);
                        });
                    }
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_leave_guild(move |gid| {
            let Ok(gid) = gid.parse::<Id>() else { return };
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.leave_guild(gid) {
                    Ok(()) => c.reload_all(None),
                    Err(e) => c.set_status(e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_accept_invite(move || {
            let Some(code) = c.offered.lock().unwrap().take() else { return };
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
    wire_settings(&window, &ctx);
    wire_admin(&window, &ctx);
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
                    Ok(g) => {
                        let _ = c.ui.upgrade_in_event_loop(|w| w.set_modal(0));
                        c.reload_all(Some(g.id));
                    }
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
        window.on_set_ptt(move |p| c.set_ptt_pref(p));
        let c = ctx.clone();
        window.on_leave_voice(move || c.voice_send(VoiceCmd::Leave));
    }
    {
        let c = ctx.clone();
        window.on_logout(move || c.logout());
    }

    window.run()
}

impl Ctx {
    /// Sai da conta (já na thread da UI): encerra voz/gateway e volta ao login.
    fn logout(&self) {
        self.voice_send(VoiceCmd::Leave);
        self.generation.fetch_add(1, Ordering::SeqCst);
        clear_session();
        *self.st.lock().unwrap() = State::default();
        if let Some(w) = self.ui.upgrade() {
            w.set_logged_in(false);
            w.set_status("".into());
            w.set_invite_code("".into());
            w.set_modal(0);
            let s = w.global::<Settings>();
            s.set_open(false);
            s.set_msg("".into());
            s.set_page(0);
        }
    }

    /// Resultado de uma ação da página de configurações: mostra na linha de status.
    fn settings_result(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let s = w.global::<Settings>();
            s.set_busy(false);
            s.set_msg_ok(ok);
            s.set_msg(msg.into());
        });
    }

    /// Roda `f` numa thread com a Api, marcando a página como ocupada.
    fn settings_task(&self, f: impl FnOnce(&Ctx, Api) + Send + 'static) {
        let Some(api) = self.api() else { return };
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(|w| {
            let s = w.global::<Settings>();
            s.set_busy(true);
            s.set_msg("".into());
        });
        thread::spawn(move || f(&c, api));
    }
}

fn wire_settings(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Settings>();
    {
        let c = ctx.clone();
        s.on_logout(move || c.logout());
        let c = ctx.clone();
        s.on_ptt_changed(move |p| c.set_ptt_pref(p));
    }
    {
        let c = ctx.clone();
        s.on_capture_ptt_key(move || {
            let c = c.clone();
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_capturing(true));
            thread::spawn(move || {
                // Esc ou 8 s sem tecla = cancela e mantém a atual.
                if let Some(vk) = keys::wait_for_key(Duration::from_secs(8)) {
                    {
                        let mut p = c.prefs.lock().unwrap();
                        p.ptt_vk = vk;
                        save_prefs(&p);
                    }
                    c.voice_send(VoiceCmd::SetPttKey(vk));
                }
                let name = keys::vk_name(c.prefs.lock().unwrap().ptt_vk);
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let s = w.global::<Settings>();
                    s.set_capturing(false);
                    s.set_ptt_key_name(name.into());
                });
            });
        });
    }
    {
        let c = ctx.clone();
        s.on_save_name(move |name| {
            let name = name.trim().to_string();
            if name.is_empty() {
                c.settings_result(false, "O nome não pode ficar vazio.");
                return;
            }
            c.settings_task(move |c, api| match api.update_display_name(&name) {
                Ok(u) => {
                    if let Some(me) = c.st.lock().unwrap().user.as_mut() {
                        *me = u;
                    }
                    c.push_sidebar();
                    c.settings_result(true, "Nome atualizado.");
                }
                Err(e) => c.settings_result(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        s.on_change_password(move |cur, new| {
            let (cur, new) = (cur.to_string(), new.to_string());
            if cur.is_empty() || new.is_empty() {
                c.settings_result(false, "Preencha a senha atual e a nova.");
                return;
            }
            c.settings_task(move |c, api| match api.change_password(&cur, &new) {
                Ok(()) => c.settings_result(true, "Senha alterada."),
                Err(e) => c.settings_result(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        s.on_delete_account(move |pw| {
            let pw = pw.to_string();
            if pw.is_empty() {
                c.settings_result(false, "Digite sua senha para confirmar.");
                return;
            }
            c.settings_task(move |c, api| match api.delete_me(&pw) {
                Ok(()) => {
                    let c2 = c.clone();
                    let _ = c.ui.upgrade_in_event_loop(move |_| c2.logout());
                }
                Err(e) => c.settings_result(false, e),
            });
        });
    }
}

fn dmhm(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%d/%m %H:%M").to_string())
        .unwrap_or_default()
}

/// "em 3 dias", "em 5 h", "agora" a partir de ms restantes.
fn expires_in(ms: i64) -> String {
    let h = ms / 3_600_000;
    if h >= 48 {
        format!("em {} dias", h / 24)
    } else if h >= 1 {
        format!("em {h} h")
    } else {
        "em < 1 h".into()
    }
}

fn role_label(r: Role) -> &'static str {
    match r {
        Role::Owner => "Dono",
        Role::Admin => "Admin",
        Role::Member => "Membro",
    }
}

impl Ctx {
    fn admin_msg(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let a = w.global::<Admin>();
            a.set_msg_ok(ok);
            a.set_msg(msg.into());
        });
    }

    /// Roda `f` numa thread, marcando o painel como ocupado até acabar.
    fn admin_task(&self, f: impl FnOnce(&Ctx, Api) + Send + 'static) {
        let Some(api) = self.api() else { return };
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(|w| {
            let a = w.global::<Admin>();
            a.set_busy(true);
            a.set_msg("".into());
        });
        thread::spawn(move || {
            f(&c, api);
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Admin>().set_busy(false));
        });
    }

    fn my_role(&self) -> Role {
        self.st.lock().unwrap().user.as_ref().map(|u| u.role).unwrap_or_default()
    }

    /// Carrega os dados de uma aba (chamar dentro de `admin_task`).
    fn admin_load(&self, api: &Api, tab: i32) {
        let r: Result<(), String> = (|| {
            match tab {
                0 => {
                    let o = api.overview()?;
                    let n_inv = api.admin_invites()?.len();
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_n_users(o.users.to_string().into());
                        a.set_n_guilds(o.guilds.to_string().into());
                        a.set_n_channels(o.channels.to_string().into());
                        a.set_n_messages(o.messages.to_string().into());
                        a.set_n_online(o.online.to_string().into());
                        a.set_n_invites(n_inv.to_string().into());
                    });
                }
                1 => {
                    let users = api.list_users()?;
                    let (me, my_id) = {
                        let s = self.st.lock().unwrap();
                        (
                            s.user.as_ref().map(|u| u.role).unwrap_or_default(),
                            s.user.as_ref().map(|u| u.id),
                        )
                    };
                    let rows: Vec<AdminMember> = users
                        .into_iter()
                        .map(|au| {
                            let email = au.email.unwrap_or_default();
                            let u = au.user;
                            let other = Some(u.id) != my_id && u.role != Role::Owner;
                            AdminMember {
                                username: u.username.clone().into(),
                                initials: initials(&u.display_name).into(),
                                tint: rgb(avatar_color(u.id)),
                                name: u.display_name.into(),
                                role: role_label(u.role).into(),
                                role_key: u.role.as_str().into(),
                                // Só o dono muda cargos (inclusive de outros donos).
                                can_edit_role: me == Role::Owner,
                                can_remove: other && me.can_manage(u.role),
                                email: email.into(),
                                // Nome/e-mail: dono edita qualquer conta; admin, membros e a si mesmo.
                                can_edit: Some(u.id) == my_id || me.can_manage(u.role),
                            }
                        })
                        .collect();
                    let _ = self
                        .ui
                        .upgrade_in_event_loop(move |w| w.global::<Admin>().set_members(model(rows)));
                }
                2 => {
                    let owner = self.my_role() == Role::Owner;
                    let rows: Vec<AdminGuildRow> = api
                        .admin_guilds()?
                        .into_iter()
                        .map(|g| AdminGuildRow {
                            id: g.id.to_string().into(),
                            name: g.name.into(),
                            owner: g.owner_name.into(),
                            members: g.members.to_string().into(),
                            can_delete: owner,
                        })
                        .collect();
                    let _ = self
                        .ui
                        .upgrade_in_event_loop(move |w| w.global::<Admin>().set_guilds(model(rows)));
                }
                3 => {
                    let smtp = api.auth_config().map(|c| c.smtp).unwrap_or(false);
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map(|d| d.as_millis() as i64)
                        .unwrap_or(0);
                    let rows: Vec<AdminInviteRow> = api
                        .admin_invites()?
                        .into_iter()
                        .map(|i| AdminInviteRow {
                            code: i.code.into(),
                            email: i.email.unwrap_or_default().into(),
                            uses: i.uses_left.to_string().into(),
                            expires: i.expires_at.map(|t| expires_in(t - now)).unwrap_or_default().into(),
                        })
                        .collect();
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_smtp(smtp);
                        a.set_invites(model(rows));
                    });
                }
                _ => return self.admin_load_logs(api, "", "", false),
            }
            Ok(())
        })();
        if let Err(e) = r {
            self.admin_msg(false, e);
        }
    }

    fn admin_load_logs(&self, api: &Api, action: &str, actor: &str, more: bool) -> Result<(), String> {
        let before = if more { self.st.lock().unwrap().admin_logs.last().map(|l| l.id) } else { None };
        let page = api.logs(
            Some(action).filter(|s| !s.trim().is_empty()),
            Some(actor).filter(|s| !s.trim().is_empty()),
            before,
        )?;
        let has_more = page.len() >= 50;
        let rows: Vec<LogRow> = {
            let mut s = self.st.lock().unwrap();
            if more {
                s.admin_logs.extend(page);
            } else {
                s.admin_logs = page;
            }
            s.admin_logs
                .iter()
                .map(|l| LogRow {
                    time: dmhm(l.ts).into(),
                    actor: l.actor_name.clone().into(),
                    action: l.action.clone().into(),
                    target: l.target.clone().into(),
                    detail: l.detail.clone().into(),
                })
                .collect()
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let a = w.global::<Admin>();
            a.set_logs(model(rows));
            a.set_more_logs(has_more);
        });
        Ok(())
    }
}

fn wire_admin(window: &MainWindow, ctx: &Ctx) {
    let a = window.global::<Admin>();
    {
        let c = ctx.clone();
        a.on_load(move |tab| c.admin_task(move |c, api| c.admin_load(&api, tab)));
    }
    {
        let c = ctx.clone();
        a.on_set_role(move |username, role| {
            let username = username.to_string();
            let role = Role::parse(&role);
            c.admin_task(move |c, api| match api.set_role(&username, role) {
                Ok(u) => {
                    // Se mudei o meu próprio cargo, a tela precisa refletir (ex.: perdi o acesso).
                    let mine = {
                        let mut s = c.st.lock().unwrap();
                        match s.user.as_mut() {
                            Some(me) if me.id == u.id => {
                                me.role = u.role;
                                true
                            }
                            _ => false,
                        }
                    };
                    if mine {
                        c.push_sidebar();
                        if !u.role.can_invite_accounts() {
                            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_page(0));
                            return;
                        }
                    }
                    c.admin_load(&api, 1);
                    c.admin_msg(true, "Cargo atualizado.");
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_create_invite(move |uses| {
            let uses = uses.trim().parse::<i32>().unwrap_or(1).clamp(1, 100);
            c.admin_task(move |c, api| match api.create_account_invite_n(uses) {
                Ok(i) => {
                    let link = invite_link(&api.base, &i.code);
                    let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link.clone()));
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Admin>().set_new_link(link.into()));
                    c.admin_load(&api, 3);
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_create_single(move |email, days, send| {
            let email = email.trim().to_string();
            if email.is_empty() {
                c.admin_msg(false, "Informe o e-mail da pessoa.");
                return;
            }
            let Ok(days) = days.trim().parse::<i32>() else {
                c.admin_msg(false, "Validade: informe o número de dias.");
                return;
            };
            if !(1..=365).contains(&days) {
                c.admin_msg(false, "Validade: de 1 a 365 dias.");
                return;
            }
            c.admin_task(move |c, api| match api.create_single_invite(&email, days, send) {
                Ok(i) => {
                    let link = invite_link(&api.base, &i.code);
                    if !(send && i.emailed) {
                        let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link.clone()));
                    }
                    // Enviado por e-mail: não há link para mostrar/copiar.
                    let l = if send && i.emailed { String::new() } else { link.clone() };
                    let _ = c.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_new_link(l.into());
                        a.set_single_email("".into());
                    });
                    c.admin_load(&api, 3);
                    if send && i.emailed {
                        c.admin_msg(true, format!("Convite enviado para {email}."));
                    } else if send {
                        c.admin_msg(false, "Não consegui enviar o e-mail. O link foi copiado: mande você mesmo.");
                    }
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_update_user(move |orig, new_name, new_email| {
            let (orig, new_name, new_email) = (orig.to_string(), new_name.trim().to_string(), new_email.trim().to_string());
            c.admin_task(move |c, api| {
                let n = Some(new_name.as_str()).filter(|n| !n.is_empty() && *n != orig);
                let e = Some(new_email.as_str()).filter(|e| !e.is_empty());
                match api.admin_update_user(&orig, n, e) {
                    Ok(u) => {
                        let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Admin>().set_edit_user("".into()));
                        // Se editei a mim mesmo, o menu e Minha conta precisam refletir.
                        let mine = {
                            let mut s = c.st.lock().unwrap();
                            match s.user.as_mut() {
                                Some(me) if me.id == u.user.id => {
                                    me.username = u.user.username.clone();
                                    me.display_name = u.user.display_name.clone();
                                    true
                                }
                                _ => false,
                            }
                        };
                        if mine {
                            c.push_sidebar();
                            c.refresh_my_email();
                        }
                        c.admin_load(&api, 1);
                        c.admin_msg(true, "Conta atualizada.");
                    }
                    Err(e) => c.admin_msg(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_copy_link(move |code| {
            let Some(api) = c.api() else { return };
            let link = invite_link(&api.base, &code);
            let ok = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link)).is_ok();
            c.admin_msg(ok, if ok { "Link copiado." } else { "Não consegui copiar." });
        });
    }
    {
        let c = ctx.clone();
        a.on_remove_user(move |username| {
            let username = username.to_string();
            c.admin_task(move |c, api| match api.delete_user(&username) {
                Ok(()) => {
                    c.admin_load(&api, 1);
                    c.admin_msg(true, "Conta removida.");
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_delete_guild(move |id| {
            let Ok(id) = id.parse::<Id>() else { return };
            c.admin_task(move |c, api| match api.delete_guild(id) {
                Ok(()) => {
                    c.admin_load(&api, 2);
                    c.admin_msg(true, "Servidor apagado.");
                    c.reload_all(None);
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_revoke(move |code| {
            let code = code.to_string();
            c.admin_task(move |c, api| match api.revoke_invite(&code) {
                Ok(()) => {
                    c.admin_load(&api, 3);
                    c.admin_msg(true, "Convite revogado.");
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_search_logs(move |action, actor| {
            let (action, actor) = (action.to_string(), actor.to_string());
            c.admin_task(move |c, api| {
                if let Err(e) = c.admin_load_logs(&api, &action, &actor, false) {
                    c.admin_msg(false, e);
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_more_logs_clicked(move || {
            let (action, actor) = match c.ui.upgrade() {
                Some(w) => {
                    let a = w.global::<Admin>();
                    (a.get_log_action().to_string(), a.get_log_actor().to_string())
                }
                None => return,
            };
            c.admin_task(move |c, api| {
                if let Err(e) = c.admin_load_logs(&api, &action, &actor, true) {
                    c.admin_msg(false, e);
                }
            });
        });
    }
}
