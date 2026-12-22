//! Estado do app (sinais do Leptos), carregamento de dados e WebSocket de eventos.
use std::collections::{HashMap, HashSet};

use futures_util::StreamExt;
use gloo_net::websocket::{futures::WebSocket, Message as Ws};
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::api::{self, Api};
use crate::look::Look;

/// Quanto tempo um aviso fica na tela (o CSS da linha de tempo usa o mesmo valor).
pub const TOAST_MS: u32 = 4000;
#[derive(Clone, Copy, PartialEq)]
pub enum ToastKind { Ok, Err, Info }
#[derive(Clone, PartialEq)]
pub struct Toast { pub id: u32, pub kind: ToastKind, pub text: String }

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    pub async fn leave() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn bottom(id: &str);
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn theme(look: &str);
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Home,
    Chat,
    Call,
    Settings,
    Appearance,
    Security,
    Devices,
    Members,
    Notifications,
    Voice,
    AdminServer,
    /// Configurações > Meu perfil (edição).
    EditProfile,
}

#[derive(Clone, Copy)]
pub struct Ctx {
    pub base: RwSignal<String>,
    pub token: RwSignal<Option<String>>,
    pub user: RwSignal<Option<User>>,
    pub me: RwSignal<Option<MeResp>>,
    pub guild: RwSignal<Option<Guild>>,
    pub channels: RwSignal<Vec<Channel>>,
    pub cats: RwSignal<Vec<Category>>,
    /// Último canal do servidor aberto (para voltar a ele depois de uma DM).
    pub last_chan: RwSignal<Option<Channel>>,
    pub cur: RwSignal<Option<Channel>>,
    pub cur_title: RwSignal<String>,
    /// Se a conversa aberta é uma DM: o outro usuário.
    pub cur_dm: RwSignal<Option<User>>,
    pub msgs: RwSignal<Vec<Message>>,
    /// As mensagens da conversa aberta já chegaram? (para só então dizer que está vazia)
    pub msgs_ok: RwSignal<bool>,
    /// A lista de canais já chegou?
    pub chans_ok: RwSignal<bool>,
    /// Mensagem com o menu de ações aberto, a que está sendo respondida e a que está sendo editada.
    pub menu: RwSignal<Option<Message>>,
    pub reply: RwSignal<Option<Message>>,
    pub editing: RwSignal<Option<Message>>,
    pub online: RwSignal<HashSet<Id>>,
    pub members: RwSignal<Vec<MemberInfo>>,
    pub roles: RwSignal<Vec<RoleDef>>,
    pub dms: RwSignal<DmHome>,
    pub people: RwSignal<Vec<DmPerson>>,
    pub perms: RwSignal<Vec<String>>,
    pub vstates: RwSignal<Vec<VoiceState>>,
    pub voice: RwSignal<Option<Id>>,
    /// Nome do canal de voz aberto na tela da call.
    pub vname: RwSignal<String>,
    /// Coroa do Dono supremo (quem é, ícone e onde aparece).
    pub crown: RwSignal<Option<CrownDto>>,
    pub voice_since: RwSignal<f64>,
    pub speaking: RwSignal<HashSet<String>>,
    /// De quem é a transmissão que estou assistindo na call.
    pub watch: RwSignal<Option<Id>>,
    pub mic_off: RwSignal<bool>,
    /// O aparelho cortou o microfone sozinho (iPhone com o Novinho em segundo plano).
    pub mic_cut: RwSignal<bool>,
    /// Mudo imposto por um moderador: (microfone, fone). Enquanto valer, não dá para desmutar.
    pub forced: RwSignal<(bool, bool)>,
    /// Como eu tinha deixado (microfone, fone) mudos antes de o moderador mutar.
    pub own_mute: RwSignal<(bool, bool)>,
    /// Quem silenciei "só para mim" (no app de PC) e em que estadia na call.
    pub hushed: RwSignal<(Vec<String>, MuteMarks)>,
    /// Quem está digitando: (canal, nome, até quando em ms).
    pub typing: RwSignal<Vec<(Id, Id, String, f64)>>,
    /// Sobe a cada aviso que muda dados do painel: as abas abertas recarregam sozinhas.
    pub admin_tick: RwSignal<u32>,
    /// Há alterações não salvas no painel (sair pergunta antes) e a saída que espera a resposta.
    pub dirty: RwSignal<bool>,
    /// Molduras e fotos quadradas (VIP) de quem tem.
    pub frames: RwSignal<Vec<AvatarFrame>>,
    /// Cor da foto e da capa escolhidas por cada pessoa (no app de PC).
    pub colors: RwSignal<Vec<ProfileColors>>,
    pub leave: RwSignal<Option<Callback<()>>>,
    pub deaf: RwSignal<bool>,
    pub cam: RwSignal<bool>,
    pub scr: RwSignal<bool>,
    pub screen: RwSignal<Screen>,
    /// Tela de baixo (início ou conversa) enquanto uma janela está aberta por cima.
    pub under: RwSignal<Screen>,
    /// A conversa (ou o início) para onde voltar ao minimizar a call.
    pub prev: RwSignal<Screen>,
    /// Coluna de membros à direita (só no PC).
    pub show_members: RwSignal<bool>,
    /// Categorias recolhidas na lista de canais.
    pub collapsed: RwSignal<HashSet<Id>>,
    pub card: RwSignal<Option<Id>>,
    /// janela de recorte de imagem aberta
    pub crop: RwSignal<Option<crate::crop::CropReq>>,
    pub sheet: RwSignal<bool>,
    /// Busca rápida de pessoas e canais (Ctrl+K).
    pub quick: RwSignal<bool>,
    /// Mensagens fixadas da conversa aberta e a lista delas aberta.
    pub pins: RwSignal<Vec<Message>>,
    pub pins_open: RwSignal<bool>,
    /// avisos flutuantes (o mais novo por último)
    pub toasts: RwSignal<Vec<Toast>>,
    pub av_ver: RwSignal<u32>,
    pub unread: RwSignal<HashSet<Id>>,
    /// Quantas chegaram com o site aberto, para o número na bolinha.
    pub unread_n: RwSignal<HashMap<Id, u32>>,
    pub generation: RwSignal<u32>,
    // aparência
    /// O texto da conta como veio do servidor (com os campos que só o app usa).
    pub look_raw: RwSignal<serde_json::Map<String, serde_json::Value>>,
    pub look_ready: RwSignal<bool>,
    /// A aparência que vale: a da conta, sem o que o VIP não libera.
    pub look: Memo<Look>,
    // entrada
    pub ticket: RwSignal<Option<String>>,
    pub signup: RwSignal<bool>,
    pub invite: RwSignal<Option<InvitePreview>>,
    pub invite_code: RwSignal<String>,
    pub invite_link: RwSignal<bool>,
    pub setup: RwSignal<Option<MfaSetupResp>>,
    pub recovery: RwSignal<Vec<String>>,
    pub held: RwSignal<Option<AuthResp>>,
    pub err: RwSignal<String>,
}

pub fn store() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}
pub fn sget(k: &str) -> Option<String> {
    store()?.get_item(k).ok()?
}
pub fn sset(k: &str, v: &str) {
    if let Some(s) = store() {
        let _ = s.set_item(k, v);
    }
}

pub fn origin() -> String {
    web_sys::window().and_then(|w| w.location().origin().ok()).unwrap_or_default()
}

impl Ctx {
    pub fn new() -> Self {
        let n = |v: &str| RwSignal::new(v.to_string());
        let (user, perms) = (RwSignal::new(None::<User>), RwSignal::new(Vec::<String>::new()));
        let (look_raw, look_ready) = (RwSignal::new(serde_json::Map::new()), RwSignal::new(false));
        let first = crate::look::cached();
        let look = Memo::new(move |_| {
            if !look_ready.get() {
                return first.clone();
            }
            let owner = user.with(|u| u.as_ref().is_some_and(|u| u.role == Role::Owner));
            look_raw.with(Look::read).strip(|p| owner || perms.with(|v| v.iter().any(|x| x == p)))
        });
        Ctx {
            base: n(&origin()),
            token: RwSignal::new(None),
            user,
            me: RwSignal::new(None),
            guild: RwSignal::new(None),
            channels: RwSignal::new(vec![]),
            cur: RwSignal::new(None),
            cur_title: n(""),
            cur_dm: RwSignal::new(None),
            msgs: RwSignal::new(vec![]),
            msgs_ok: RwSignal::new(false),
            chans_ok: RwSignal::new(false),
            online: RwSignal::new(HashSet::new()),
            members: RwSignal::new(vec![]),
            roles: RwSignal::new(vec![]),
            dms: RwSignal::new(DmHome::default()),
            people: RwSignal::new(vec![]),
            cats: RwSignal::new(vec![]),
            last_chan: RwSignal::new(None),
            menu: RwSignal::new(None),
            reply: RwSignal::new(None),
            editing: RwSignal::new(None),
            perms,
            vstates: RwSignal::new(vec![]),
            voice: RwSignal::new(None),
            vname: RwSignal::new(String::new()),
            crown: RwSignal::new(None),
            voice_since: RwSignal::new(0.0),
            speaking: RwSignal::new(HashSet::new()),
            watch: RwSignal::new(None),
            mic_off: RwSignal::new(false),
            mic_cut: RwSignal::new(false),
            forced: RwSignal::new((false, false)),
            own_mute: RwSignal::new((false, false)),
            hushed: RwSignal::new(Default::default()),
            typing: RwSignal::new(vec![]),
            admin_tick: RwSignal::new(0),
            dirty: RwSignal::new(false),
            frames: RwSignal::new(vec![]),
            colors: RwSignal::new(vec![]),
            leave: RwSignal::new(None),
            deaf: RwSignal::new(false),
            cam: RwSignal::new(false),
            scr: RwSignal::new(false),
            screen: RwSignal::new(Screen::Home),
            under: RwSignal::new(Screen::Home),
            prev: RwSignal::new(Screen::Home),
            show_members: RwSignal::new(sget("show_members").is_none_or(|v| v == "1")),
            collapsed: RwSignal::new(sget("collapsed").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()),
            card: RwSignal::new(None),
            crop: RwSignal::new(None),
            sheet: RwSignal::new(false),
            quick: RwSignal::new(false),
            pins: RwSignal::new(vec![]),
            pins_open: RwSignal::new(false),
            toasts: RwSignal::new(Vec::new()),
            av_ver: RwSignal::new(0),
            unread: RwSignal::new(HashSet::new()),
            unread_n: RwSignal::new(HashMap::new()),
            generation: RwSignal::new(0),
            look_raw,
            look_ready,
            look,
            ticket: RwSignal::new(None),
            signup: RwSignal::new(false),
            invite: RwSignal::new(None),
            invite_code: n(""),
            invite_link: RwSignal::new(false),
            setup: RwSignal::new(None),
            recovery: RwSignal::new(vec![]),
            held: RwSignal::new(None),
            err: n(""),
        }
    }

    pub fn api(&self) -> Api {
        Api { base: self.base.get_untracked(), token: self.token.get_untracked().unwrap_or_default() }
    }
    pub fn tok(&self) -> String {
        self.token.get_untracked().unwrap_or_default()
    }
    pub fn base_url(&self) -> String {
        self.base.get_untracked()
    }
    fn push_toast(&self, kind: ToastKind, text: String) {
        static SEQ: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
        let id = SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let t = self.toasts;
        t.update(|v| {
            v.retain(|x| x.text != text);
            v.push(Toast { id, kind, text });
            while v.len() > 4 { v.remove(0); }
        });
        spawn_local(async move {
            TimeoutFuture::new(TOAST_MS).await;
            t.update(|v| v.retain(|x| x.id != id));
        });
    }
    /// Aviso vermelho: algo deu errado.
    pub fn fail(&self, e: impl Into<String>) {
        self.push_toast(ToastKind::Err, e.into());
    }
    /// Aviso verde: deu certo.
    pub fn ok(&self, e: impl Into<String>) {
        self.push_toast(ToastKind::Ok, e.into());
    }
    /// Aviso neutro: só informa.
    pub fn info(&self, e: impl Into<String>) {
        self.push_toast(ToastKind::Info, e.into());
    }
    pub fn perm(&self, p: &str) -> bool {
        let u = self.user.get();
        u.is_some_and(|u| u.role == Role::Owner) || self.perms.get().iter().any(|x| x == p)
    }
    /// O mesmo que `perm`, sem ficar de olho em mudanças (para usar em cliques).
    pub fn perm_now(&self, p: &str) -> bool {
        untrack(|| self.perm(p))
    }
}

// ---- "visto por último" de cada canal, para a bolinha de não lido ----
fn seen_map() -> HashMap<Id, Id> {
    sget("novinho_seen").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
pub fn mark_seen(c: Ctx, cid: Id, last: Id) {
    let mut m = seen_map();
    if m.get(&cid).is_none_or(|x| *x < last) {
        m.insert(cid, last);
        if let Ok(s) = serde_json::to_string(&m) {
            sset("novinho_seen", &s);
        }
    }
    clear_unread(c, cid);
}
fn clear_unread(c: Ctx, cid: Id) {
    c.unread.update(|u| {
        u.remove(&cid);
    });
    c.unread_n.update(|u| {
        u.remove(&cid);
    });
}
fn recompute_unread(c: Ctx) {
    let seen = seen_map();
    let cur = c.cur.get_untracked().map(|x| x.id);
    let set: HashSet<Id> = c
        .channels
        .get_untracked()
        .iter()
        .filter(|ch| ch.kind == ChannelKind::Text && Some(ch.id) != cur)
        .filter(|ch| matches!((ch.last_message_id, seen.get(&ch.id)), (Some(l), Some(s)) if l > *s))
        .map(|ch| ch.id)
        .chain(c.dms.get_untracked().items.iter().filter_map(|d| {
            let id = d.channel_id.filter(|id| Some(*id) != cur)?;
            matches!((d.last_message_id, seen.get(&id)), (Some(l), Some(s)) if l > *s).then_some(id)
        }))
        // o que já estava marcado com o site aberto continua marcado
        .chain(c.unread_n.get_untracked().keys().copied())
        .collect();
    c.unread.set(set);
}

// ---- entrada e saída ----
pub fn signed_in(c: Ctx, mut r: AuthResp) {
    if r.token.is_some() && !r.recovery_codes.is_empty() {
        // ativou o 2FA agora: mostra os códigos de recuperação antes de entrar
        c.recovery.set(std::mem::take(&mut r.recovery_codes));
        c.setup.set(None);
        c.held.set(Some(r));
        return;
    }
    if let (Some(t), Some(u)) = (r.token, r.user) {
        sset("novinho_token", &t);
        c.ticket.set(None);
        c.err.set(String::new());
        c.user.set(Some(u));
        c.screen.set(Screen::Home);
        c.token.set(Some(t.clone()));
        start_gateway(c, t);
    } else if let Some(tk) = r.ticket {
        c.ticket.set(Some(tk.clone()));
        if r.mfa_setup_required {
            spawn_local(async move {
                match api::setup_start(&c.base_url(), &tk).await {
                    Ok(s) => c.setup.set(Some(s)),
                    Err(e) => c.err.set(e),
                }
            });
        }
    }
}

pub fn logout(c: Ctx) {
    c.generation.update(|g| *g += 1);
    spawn_local(async move {
        let _ = leave().await;
    });
    if let Some(s) = store() {
        let _ = s.remove_item("novinho_token");
    }
    c.token.set(None);
    c.user.set(None);
    c.voice.set(None);
    crate::call::forget_forced(c);
    c.hushed.set(Default::default());
    c.channels.set(vec![]);
    c.msgs.set(vec![]);
    c.cur.set(None);
    c.cur_dm.set(None);
    c.pins.set(vec![]);
    c.unread.set(Default::default());
    c.unread_n.set(Default::default());
    // a próxima conta deste aparelho não herda a aparência desta
    c.look_raw.set(Default::default());
    c.perms.set(vec![]);
    c.look_ready.set(true);
    c.prev.set(Screen::Home);
    c.screen.set(Screen::Home);
}

// ---- carregar dados ----
pub async fn load_channels(c: Ctx) {
    let a = c.api();
    let Some(g) = c.guild.get_untracked() else { return };
    if let Ok(k) = a.categories(g.id).await {
        c.cats.set(k);
    }
    match a.channels(g.id).await {
        Ok(mut v) => {
            v.sort_by_key(|ch| (ch.position, ch.id));
            c.channels.set(v);
            c.chans_ok.set(true);
            recompute_unread(c);
        }
        Err(e) => c.fail(e),
    }
}

pub async fn load_dms(c: Ctx) {
    let a = c.api();
    if let Ok(h) = a.dms().await {
        c.dms.set(h);
        recompute_unread(c);
    }
    if let Ok(p) = a.dm_people().await {
        c.people.set(p);
    }
}

pub async fn load_members(c: Ctx) {
    let a = c.api();
    let Some(g) = c.guild.get_untracked() else { return };
    if let Ok(m) = a.members(g.id).await {
        c.members.set(m);
    }
    if let Ok(p) = a.perms().await {
        c.perms.set(p.perms);
    }
    // quem gerencia cargos recebe a lista com as permissões (a pública vem sem elas)
    let full = if c.perms.get_untracked().iter().any(|p| p == "manage_roles") { a.admin_roles().await.ok() } else { None };
    let r = match full { Some(r) => Some(r), None => a.roles().await.ok() };
    if let Some(r) = r {
        c.roles.set(r);
    }
    if let Ok(k) = a.crown().await {
        c.crown.set(Some(k));
    }
    if let Ok(f) = a.avatar_frames().await {
        c.frames.set(f);
    }
    if let Ok(v) = a.profile_colors().await {
        c.colors.set(v);
    }
}

async fn boot(c: Ctx) {
    let a = c.api();
    match a.guilds().await {
        Ok(gs) => c.guild.set(gs.into_iter().next()),
        Err(e) => return c.fail(e),
    }
    if let Ok(m) = a.me().await {
        c.me.set(Some(m));
    }
    load_channels(c).await;
    load_members(c).await;
    crate::look::load(c).await;
    load_dms(c).await;
    if let Some(g) = c.guild.get_untracked() {
        if let Ok(v) = a.voice_states(g.id).await {
            crate::call::fresh_states(c, v);
        }
    }
}

// ---- WebSocket ----
fn ws_url(base: &str, token: &str) -> String {
    let b = base.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    // o servidor mostra para os outros de onde estou (celular / computador)
    format!("{b}/gateway?token={token}&p={}", crate::call::platform())
}

pub fn start_gateway(c: Ctx, token: String) {
    c.generation.update(|g| *g += 1);
    let me = c.generation.get_untracked();
    spawn_local(async move {
        let mut wait = 1000;
        while c.generation.get_untracked() == me {
            if let Ok(mut ws) = WebSocket::open(&ws_url(&c.base_url(), &token)) {
                while let Some(m) = ws.next().await {
                    if c.generation.get_untracked() != me {
                        return;
                    }
                    let Ok(Ws::Bytes(b)) = m else { continue };
                    let Ok(ev) = rmp_serde::from_slice::<Event>(&b) else { continue };
                    wait = 1000;
                    on_event(c, ev).await;
                }
            }
            if c.generation.get_untracked() != me {
                return;
            }
            TimeoutFuture::new(wait).await;
            wait = (wait * 2).min(15_000);
        }
    });
}

async fn on_event(c: Ctx, ev: Event) {
    match ev {
        Event::Ready { user, online, .. } => {
            c.user.set(Some(user));
            c.online.set(online.into_iter().collect());
            boot(c).await;
            // reconectou: reafirma ao servidor em que call estou (senão some da lista dos outros)
            crate::call::resend_status(c);
            c.admin_tick.update(|t| *t += 1);
        }
        Event::PresenceUpdate { user_id, online, platform } => {
            // por onde a pessoa está (ícone de celular / computador na lista de membros)
            if c.members.with_untracked(|v| v.iter().any(|m| m.user.id == user_id && m.platform != platform)) {
                c.members.update(|v| if let Some(m) = v.iter_mut().find(|m| m.user.id == user_id) { m.platform = platform.clone() });
            }
            c.online.update(|s| {
                if online {
                    s.insert(user_id);
                } else {
                    s.remove(&user_id);
                }
            })
        }
        Event::Typing { channel_id, user } => {
            if c.user.get_untracked().is_some_and(|u| u.id == user.id) {
                return;
            }
            let until = crate::ui::now() + 6000.0;
            c.typing.update(|v| {
                v.retain(|x| !(x.0 == channel_id && x.1 == user.id));
                v.push((channel_id, user.id, user.display_name.clone(), until));
            });
            spawn_local(async move {
                TimeoutFuture::new(6100).await;
                let n = crate::ui::now();
                c.typing.update(|v| v.retain(|x| x.3 > n));
            });
        }
        Event::MessageCreate(m) => {
            // quem mandou a mensagem parou de digitar
            c.typing.update(|v| v.retain(|x| !(x.0 == m.channel_id && x.1 == m.author.id)));
            let viewing = c.cur.get_untracked().is_some_and(|ch| ch.id == m.channel_id) && matches!(c.screen.get_untracked(), Screen::Chat);
            let is_cur = c.cur.get_untracked().is_some_and(|ch| ch.id == m.channel_id);
            let known = c.channels.get_untracked().iter().any(|ch| ch.id == m.channel_id);
            if is_cur && !viewing_tab(c) && c.user.get_untracked().is_some_and(|u| u.id != m.author.id) {
                notify_msg(c, &m);
            }
            if is_cur {
                let id = m.id;
                let cid = m.channel_id;
                c.msgs.update(|v| if !v.iter().any(|x| x.id == m.id) { v.push(m) });
                if viewing {
                    mark_seen(c, cid, id);
                    bottom("msgs");
                }
            } else if c.user.get_untracked().is_some_and(|u| u.id != m.author.id) {
                notify_msg(c, &m);
                c.unread.update(|u| {
                    u.insert(m.channel_id);
                });
                c.unread_n.update(|u| *u.entry(m.channel_id).or_default() += 1);
            }
            if !known {
                // conversa direta: a ordem da lista muda
                load_dms(c).await;
            }
        }
        Event::MessageDelete { message_id, .. } => {
            c.msgs.update(|v| v.retain(|m| m.id != message_id));
            if c.pins.with_untracked(|v| v.iter().any(|m| m.id == message_id)) {
                c.pins.update(|v| v.retain(|m| m.id != message_id));
            }
        }
        Event::MessageUpdate(m) => {
            if c.pins.with_untracked(|v| v.iter().any(|x| x.id == m.id)) {
                load_pins(c);
            }
            c.msgs.update(|v| {
                if let Some(x) = v.iter_mut().find(|x| x.id == m.id) {
                    *x = m
                }
            })
        }
        Event::MessageMeta { channel_id, message_id, reactions, pinned, .. } => {
            c.msgs.update(|v| {
                if let Some(x) = v.iter_mut().find(|x| x.id == message_id) {
                    x.reactions = reactions;
                    x.pinned = pinned;
                }
            });
            let had = c.pins.with_untracked(|v| v.iter().any(|x| x.id == message_id));
            if had != pinned && c.cur.get_untracked().is_some_and(|x| x.id == channel_id) {
                load_pins(c);
            }
        }
        Event::UserRenamed { user } => {
            // alguém trocou o nome (ou o @): troca em tudo na hora, sem recarregar
            let id = user.id;
            let fix = |u: &mut User| if u.id == id { u.username = user.username.clone(); u.display_name = user.display_name.clone() };
            let old = c.members.with_untracked(|v| v.iter().find(|m| m.user.id == id).map(|m| m.user.username.clone()));
            c.members.update(|v| v.iter_mut().for_each(|m| fix(&mut m.user)));
            c.msgs.update(|v| v.iter_mut().for_each(|m| {
                fix(&mut m.author);
                if let (Some(r), Some(o)) = (m.reply_to.as_mut(), old.as_ref()) {
                    if &r.username == o { r.username = user.username.clone(); r.author_name = user.display_name.clone() }
                }
            }));
            c.vstates.update(|v| v.iter_mut().for_each(|x| fix(&mut x.user)));
            c.dms.update(|d| d.items.iter_mut().for_each(|x| fix(&mut x.user)));
            c.people.update(|v| v.iter_mut().for_each(|x| fix(&mut x.user)));
            if c.cur_dm.with_untracked(|u| u.as_ref().is_some_and(|u| u.id == id)) { c.cur_dm.update(|u| if let Some(u) = u { fix(u) }) }
            if c.user.with_untracked(|u| u.as_ref().is_some_and(|u| u.id == id)) { c.user.update(|u| if let Some(u) = u { fix(u) }) }
        }
        Event::ProfileUpdate { .. } => {
            c.av_ver.update(|v| *v += 1);
            // nome, descrição ou cores podem ter mudado junto
            load_members(c).await;
        }
        Event::GuildUpdate(g) => {
            c.guild.set(Some(g));
            c.admin_tick.update(|t| *t += 1);
        }
        Event::ChannelDelete { channel_id, .. } => {
            // o canal aberto foi apagado: volta para o primeiro canal de texto, como no app de PC
            let was = c.cur.get_untracked().is_some_and(|ch| ch.id == channel_id) && c.cur_dm.get_untracked().is_none();
            c.vstates.update(|v| v.retain(|x| x.channel_id != channel_id));
            load_channels(c).await;
            if was {
                if let Some(ch) = c.channels.get_untracked().into_iter().find(|x| x.kind == ChannelKind::Text && !x.name.starts_with("dm-")) {
                    let t = format!("# {}", ch.name);
                    open_channel(c, ch, t, None);
                } else {
                    c.cur.set(None);
                    c.msgs.set(vec![]);
                }
            }
        }
        Event::CategoryCreate(_) | Event::ChannelCreate(_) | Event::ChannelUpdate(_) | Event::LayoutChanged { .. } => {
            load_channels(c).await;
            // o mudo de moderador também chega por aqui: atualiza quem está em cada call
            if let Some(g) = c.guild.get_untracked() {
                if let Ok(v) = c.api().voice_states(g.id).await {
                    crate::call::fresh_states(c, v);
                }
            }
            c.admin_tick.update(|t| *t += 1);
        }
        Event::MemberJoin { .. } | Event::RolesChanged { .. } => {
            // cargos, permissões, contas criadas/apagadas/desativadas, coroa, molduras: recarrega tudo
            if let Ok(me) = c.api().me().await {
                c.user.set(Some(me.user.clone()));
                c.me.set(Some(me));
            }
            load_members(c).await;
            load_dms(c).await;
            c.admin_tick.update(|t| *t += 1);
        }
        Event::DmChanged => {
            load_dms(c).await;
            c.admin_tick.update(|t| *t += 1);
        }
        Event::VoiceUpdate { channel_id, user, status, .. } => {
            let who = user.id;
            let entered = channel_id.is_some() && c.vstates.with_untracked(|v| v.iter().all(|x| x.user.id != who));
            c.vstates.update(|v| {
                // o mudo de moderador acompanha a pessoa; quem só mudou de estado não sai do lugar
                let (fm, fd) = v.iter().find(|x| x.user.id == user.id).map(|x| (x.forced_mic, x.forced_deaf)).unwrap_or_default();
                match (v.iter().position(|x| x.user.id == user.id), channel_id) {
                    (Some(i), Some(ch)) if v[i].channel_id == ch => v[i] = VoiceState { channel_id: ch, user, forced_mic: fm, forced_deaf: fd, status, since: 0 },
                    _ => {
                        v.retain(|x| x.user.id != user.id);
                        if let Some(ch) = channel_id {
                            v.push(VoiceState { channel_id: ch, user, forced_mic: fm, forced_deaf: fd, status, since: 0 });
                        }
                    }
                }
            });
            // voltou alguém que silenciei só para mim: pergunta ao servidor se ainda vale
            if entered && c.hushed.with_untracked(|h| h.0.contains(&who.to_string())) {
                if let Some(g) = c.guild.get_untracked() {
                    if let Ok(v) = c.api().voice_states(g.id).await {
                        crate::call::fresh_states(c, v);
                    }
                }
            }
        }
        Event::VoiceForce { channel_id: None } => {
            let _ = leave().await;
            c.voice.set(None);
            crate::call::forget_forced(c);
            leave_call_screen(c);
            c.info("Você foi desconectado da call por um moderador.");
        }
        Event::VoiceForce { channel_id: Some(id) } => {
            let name = c.channels.get_untracked().into_iter().find(|x| x.id == id).map(|x| x.name).unwrap_or_default();
            crate::call::move_to(c, id, name);
            c.info("Você foi movido para outro canal de voz.");
        }
        Event::VoiceMuteForce { mic, deaf } => crate::call::apply_forced(c, mic, deaf),
        Event::SessionEnded => logout(c),
        _ => {}
    }
}

/// Abre uma conversa de texto (canal ou DM).
pub fn open_channel(c: Ctx, ch: Channel, title: String, dm: Option<User>) {
    if dm.is_none() {
        c.last_chan.set(Some(ch.clone()));
    }
    c.cur_title.set(title);
    c.cur_dm.set(dm);
    c.cur.set(Some(ch.clone()));
    c.msgs.set(vec![]);
    c.msgs_ok.set(false);
    c.reply.set(None);
    c.editing.set(None);
    c.menu.set(None);
    c.pins.set(vec![]);
    c.pins_open.set(false);
    c.screen.set(Screen::Chat);
    load_pins(c);
    spawn_local(async move {
        match c.api().messages(ch.id).await {
            Ok(mut v) => {
                // trocou de conversa antes de chegar: não mistura
                if c.cur.get_untracked().is_none_or(|x| x.id != ch.id) {
                    return;
                }
                v.sort_by_key(|m| m.id);
                if let Some(l) = v.last() {
                    mark_seen(c, ch.id, l.id);
                } else {
                    clear_unread(c, ch.id);
                }
                c.msgs.set(v);
                c.msgs_ok.set(true);
                TimeoutFuture::new(30).await;
                bottom("msgs");
            }
            Err(e) => c.fail(e),
        }
    });
}

/// Mensagens fixadas da conversa aberta.
pub fn load_pins(c: Ctx) {
    let Some(ch) = c.cur.get_untracked() else { return };
    spawn_local(async move {
        if let Ok(v) = c.api().pins(ch.id).await {
            if c.cur.get_untracked().is_some_and(|x| x.id == ch.id) {
                c.pins.set(v);
            }
        }
    });
}

pub fn open_dm_with(c: Ctx, user: User) {
    c.sheet.set(false);
    c.card.set(None);
    let existing = c.dms.get_untracked().items.iter().find(|d| d.user.id == user.id).and_then(|d| d.channel_id);
    spawn_local(async move {
        let cid = match existing {
            Some(x) => x,
            None => match c.api().dm_open(&user.username).await {
                Ok(r) => r.channel_id,
                Err(e) => return c.fail(e),
            },
        };
        let gid = c.guild.get_untracked().map(|g| g.id).unwrap_or(0);
        let ch = Channel { id: cid, guild_id: gid, name: String::new(), kind: ChannelKind::Text, category_id: None, position: 0, restricted: false, last_message_id: None };
        let title = user.display_name.clone();
        open_channel(c, ch, title, Some(user));
        load_dms(c).await;
    });
}

fn viewing_tab(_c: Ctx) -> bool {
    !web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.hidden())
}

/// Aviso (com a aba aberta): marca se a mensagem cita o meu @usuário ou @everyone.
fn notify_msg(c: Ctx, m: &Message) {
    let me = c.user.get_untracked().map(|u| u.username.to_lowercase()).unwrap_or_default();
    let t = m.content.to_lowercase();
    let mention = t.contains(&format!("@{me}")) || t.contains("@everyone");
    let body = if m.content.trim().is_empty() { "Anexo".to_string() } else { m.content.clone() };
    crate::ui::notify(&m.author.display_name, &body, mention);
}

/// Volta da DM para o servidor: no celular mostra a lista de canais; no PC reabre o último canal.
pub fn back_to_server(c: Ctx) {
    c.cur_dm.set(None);
    let wide = crate::ui::wide();
    let last = c.last_chan.get_untracked().filter(|l| c.channels.get_untracked().iter().any(|x| x.id == l.id));
    let first = c.channels.get_untracked().into_iter().find(|x| x.kind == ChannelKind::Text && !x.name.starts_with("dm-"));
    match last.or(first) {
        Some(ch) if wide => { let t = format!("# {}", ch.name); open_channel(c, ch, t, None) }
        _ => { c.cur.set(None); c.msgs.set(vec![]); c.screen.set(Screen::Home) }
    }
}

/// Fecha a janela aberta e volta para a tela de baixo (início, conversa ou call).
/// Na própria call, minimiza; na lista de membros do celular, volta para a conversa.
pub fn close_win(c: Ctx) {
    guard(c, move || {
        c.screen.set(match c.screen.get_untracked() {
            Screen::Call => c.prev.get_untracked(),
            Screen::Members => Screen::Chat,
            _ => c.under.get_untracked(),
        })
    });
}

/// A call acabou: quem estava na tela dela volta para a conversa (mesmo com uma janela por cima).
pub fn leave_call_screen(c: Ctx) {
    if c.under.get_untracked() == Screen::Call {
        c.under.set(c.prev.get_untracked());
    }
    if c.screen.get_untracked() == Screen::Call {
        c.screen.set(c.prev.get_untracked());
    }
}

/// Faz `f` na hora, ou pergunta "Sair sem salvar?" antes, se houver alteração não salva.
pub fn guard(c: Ctx, f: impl Fn() + Send + Sync + 'static) {
    if c.dirty.get_untracked() {
        c.leave.set(Some(Callback::new(move |_| f())));
    } else {
        f()
    }
}

/// Liga o aviso de alteração não salva enquanto `changed` for verdadeiro (e desliga ao fechar o editor).
pub fn track_dirty(c: Ctx, changed: impl Fn() -> bool + Send + Sync + 'static) {
    Effect::new(move |_| c.dirty.set(changed()));
    on_cleanup(move || c.dirty.set(false));
}

/// Recolhe/abre uma categoria da lista de canais (fica salvo no aparelho).
pub fn toggle_cat(c: Ctx, id: Id) {
    c.collapsed.update(|s| {
        if !s.remove(&id) {
            s.insert(id);
        }
    });
    if let Ok(v) = serde_json::to_string(&c.collapsed.get_untracked()) {
        sset("collapsed", &v);
    }
}
