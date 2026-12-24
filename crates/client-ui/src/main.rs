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
    prefs::{load_look, load_prefs, save_look, save_prefs, Look, Prefs},
    spawn_gateway,
    view::{avatar_color, base_role_id, describe_log, full_detail, log_target_user, group_members, initials, name_color_hex},

    Api, GatewayMsg,
};
use novinho_client_voice::{keys, sound::Sound, Cue, VoiceCmd, VoiceEvent, VoiceHandle};
use novinho_proto::{CrownDto, 
    AdminUser, AuditEntry, Category, Channel, ChannelKind, Event, Guild, Id, MemberInfo, Message, Perm, Role, RoleDef,
    ProfileColors, User, VoiceState, VoiceStatus,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};

mod admin_ui;
mod attach;
mod desktop;
mod dm;
mod devices;
mod extras;
mod gallery;
mod guildimg;
mod improve;

mod ipc;
mod invites;
mod msgx;
mod overlay;
mod quit;
mod inject;
mod remote;
mod shortcuts;
mod richedit;
mod richtext;
mod security;
mod style;
mod typing;
mod uninstall_entry;
mod sync;
mod unread;
mod win;
mod webauthn;
#[cfg(test)]
mod wiring_test;
#[cfg(test)]
mod compose_test;

slint::include_modules!();

use admin_ui::*;

/// Mute imposto por um moderador (mic, fone): enquanto durar, a pessoa não consegue desmutar.
/// Número do último clique para entrar numa call: só o mais novo conecta.
static JOIN_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FORCED_MIC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FORCED_DEAF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Como a própria pessoa tinha deixado (microfone, fone) mudos antes de o moderador mutar.
static OWN_MUTE: Mutex<(bool, bool)> = Mutex::new((false, false));

const DEFAULT_SERVER: &str = "https://novinho.caduu.com.br";

/// Servidor usado no login (o campo some da tela). `NOVINHO_SERVER` serve só para testes locais.
fn default_server() -> String {
    std::env::var("NOVINHO_SERVER").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| DEFAULT_SERVER.into())
}

#[derive(Default)]
struct State {
    api: Option<Api>,
    user: Option<User>,
    guilds: Vec<Guild>,
    categories: Vec<Category>,
    channels: Vec<Channel>,
    members: Vec<MemberInfo>,
    /// Quem pode ver o canal aberto (`None` = todo mundo): a lista da direita mostra só essas pessoas.
    viewers: Option<HashSet<Id>>,
    voice_states: Vec<VoiceState>,
    /// Nomes de quem está falando agora (vindo do LiveKit).
    speaking: HashSet<String>,
    /// Nomes de quem está transmitindo tela na minha call, e nome → id (identidade) no LiveKit.
    live: HashSet<String>,
    peer_ids: std::collections::HashMap<String, String>,
    /// Nomes de quem está com o microfone mutado / o fone mutado na minha call.
    muted: HashSet<String>,
    deaf: HashSet<String>,
    /// Quem está com mudo imposto por moderador (nomes).
    forced: HashSet<String>,
    /// Nomes de quem está com a câmera ligada.
    cams: HashSet<String>,
    /// Categorias recolhidas (0 = "sem categoria").
    collapsed: HashSet<Id>,
    messages: Vec<Message>,
    /// Logs já carregados no painel admin (mais novo primeiro).
    admin_logs: Vec<AuditEntry>,
    /// Permissões efetivas de quem está logado (o servidor valida de novo).
    perms: HashSet<String>,
    /// Cargos carregados na aba Cargos (para a busca local).
    roles: Vec<RoleDef>,
    /// Contas carregadas para a lista de pessoas de um cargo, e o filtro de "adicionar".
    role_users: Vec<AdminUser>,
    role_add_q: String,
    cur_guild: Id,
    cur_channel: Id,
    /// Canal de voz em que estou (0 = nenhum).
    voice_channel: Id,
    /// O que já informei ao servidor sobre mim na call (mudo, sem microfone, a quem assisto).
    my_status: VoiceStatus,
    /// Conversas diretas, não lidas por pessoa, se estou na aba "DM's" e com quem.
    dm: novinho_proto::DmHome,
    dm_unread: std::collections::HashMap<Id, usize>,
    dm_view: bool,
    dm_with: Id,
    /// Último canal do servidor aberto (para voltar da aba "DM's").
    server_channel: Id,
    /// Entrei na call sem microfone / sem fone.
    no_mic: bool,
    no_speaker: bool,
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
    /// Preferências locais (push-to-talk e sua tecla).
    prefs: Arc<Mutex<Prefs>>,
}

/// Resposta nova do servidor ou, se a busca falhou, o que já sabíamos. Numa falha de rede a lista
/// da call não pode esvaziar: isso voltaria a soltar o som de quem um moderador mutou.
fn fresh_or_keep<T>(fresh: Result<Vec<T>, String>, old: Vec<T>) -> Vec<T> {
    fresh.unwrap_or(old)
}

#[cfg(test)]
mod site_mute_tests {
    use super::{site_mute, VoiceStatus};

    #[test]
    fn site_mute_counts_but_desktop_app_does_not() {
        let st = |platform: &str, self_mute, self_deaf| VoiceStatus { platform: platform.into(), self_mute, self_deaf, ..Default::default() };
        assert_eq!(site_mute(&st("mobile", true, false)), (true, false));
        assert_eq!(site_mute(&st("pc", false, true)), (true, true));
        assert_eq!(site_mute(&st("web", false, false)), (false, false));
        // app de PC: quem manda é a sala de voz
        assert_eq!(site_mute(&st("", true, true)), (false, false));
    }
}

#[cfg(test)]
mod keep_tests {
    #[test]
    fn network_failure_keeps_what_we_knew() {
        assert_eq!(super::fresh_or_keep(Err("sem conexão".into()), vec![1, 2]), vec![1, 2]);
        assert_eq!(super::fresh_or_keep::<i32>(Ok(vec![]), vec![1]), Vec::<i32>::new());
    }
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
        .map(|t| t.format(style::clock_format()).to_string())
        .unwrap_or_default()
}

fn parse_hex(s: &str) -> Option<slint::Color> {
    let t = s.trim().trim_start_matches('#');
    if t.len() != 6 || !t.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    u32::from_str_radix(t, 16).ok().map(rgb)
}

fn color_hex(c: slint::Color) -> String {
    format!("#{:02x}{:02x}{:02x}", c.red(), c.green(), c.blue())
}

/// O Windows está no tema escuro? (erro ou ausência = escuro)
fn system_is_dark() -> bool {
    use windows_sys::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
    let key: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize\0".encode_utf16().collect();
    let val: Vec<u16> = "AppsUseLightTheme\0".encode_utf16().collect();
    let mut data: u32 = 1;
    let mut size: u32 = 4;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            val.as_ptr(),
            RRF_RT_REG_DWORD,
            std::ptr::null_mut(),
            &mut data as *mut u32 as *mut _,
            &mut size,
        )
    };
    r != 0 || data == 0
}

/// Escala da interface (a janela inteira é redesenhada ampliada/reduzida pelo Slint).
fn apply_scale(w: &MainWindow, pct: i32) {
    w.global::<Theme>().set_ui_scale_wanted(pct.clamp(75, 200) as f32 / 100.0);
}

/// Aplica uma aparência inteira (na thread da UI).
fn apply_look(w: &MainWindow, look: &Look) {
    let t = w.global::<Theme>();
    t.set_mode(look.theme);
    t.set_density(look.density);
    t.set_font_scale(look.font);
    if let Some(c) = parse_hex(&look.accent) {
        t.set_accent_base(c);
    }
    t.set_system_dark(system_is_dark());
    let s = w.global::<Settings>();
    s.set_ui_scale(look.scale);
    s.set_accent_hex(look.accent.clone().into());
    apply_scale(w, look.scale);
    style::apply(w, look);
}

fn collect_look(w: &MainWindow) -> Look {
    let t = w.global::<Theme>();
    let s = w.global::<Settings>();
    let mut look = Look {
        theme: t.get_mode(),
        density: t.get_density(),
        font: t.get_font_scale(),
        scale: s.get_ui_scale(),
        accent: color_hex(t.get_accent_base()),
        ..Look::default()
    };
    style::collect(w, &mut look);
    look
}

/// Convite aceito: mostra quem convidou e passa para a etapa 2 do cadastro.
fn apply_invite_preview(w: &MainWindow, p: novinho_proto::InvitePreview) {
    let by = p.inviter.unwrap_or_default();
    w.set_invite_initial(by.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default().into());
    w.set_invite_by(by.into());
    w.set_invite_server(p.server_name.into());
    if let Some(e) = p.email {
        w.set_email_text(e.into());
        w.set_email_locked(true);
    } else {
        w.set_email_locked(false);
    }
    w.set_register_step(2);
    w.set_error("".into());
}

/// Sem a permissão VIP, o que foi personalizado volta ao padrão (e fica salvo assim).
fn enforce_vip(ctx: &Ctx, w: &MainWindow) {
    let s = w.global::<Settings>();
    if !s.get_vip_known() {
        return;
    }
    style::set_sound_vip(ctx, w, s.get_vip_sounds());
    let mut look = collect_look(w);
    let stripped = look.strip_vip(s.get_vip_themes(), s.get_vip_colors(), s.get_vip_corners(), s.get_vip_font());
    let stripped = (!s.get_vip_layout() && look.strip_layout()) || stripped;
    if stripped {
        apply_look(w, &look);
        style::save(ctx, &look);
    }
}

/// Nome e cor dos cargos base (dono, admin, membro); o dono pode editá-los.
static BASE_ROLES: std::sync::Mutex<[(String, String); 3]> = std::sync::Mutex::new([
    (String::new(), String::new()),
    (String::new(), String::new()),
    (String::new(), String::new()),
]);

fn role_label(r: Role) -> String {
    let i = match r {
        Role::Owner => 0,
        Role::Admin => 1,
        Role::Member => 2,
    };
    let n = BASE_ROLES.lock().unwrap()[i].0.clone();
    if !n.is_empty() {
        return n;
    }
    ["Dono", "Admin", "Membro"][i].to_string()
}

/// Cor do cargo (a mesma do painel Cargos), usada no nome da pessoa em todo lugar.
fn role_color(r: Role) -> slint::Color {
    let i = match r {
        Role::Owner => 0,
        Role::Admin => 1,
        Role::Member => 2,
    };
    let hex = BASE_ROLES.lock().unwrap()[i].1.clone();
    parse_hex(&hex).unwrap_or_else(|| rgb([0xf0b232, 0x8b5cf6, 0x94a3b8][i]))
}

/// Todos os cargos (do mais alto ao mais baixo), com ordem, "separar" e "mencionar".
/// Posição do meu cargo mais alto (0 = Dono): só mexo em cargos e pessoas abaixo dela.
static MY_RANK: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1_000_000);
static ALL_ROLES: std::sync::Mutex<Vec<RoleDef>> = std::sync::Mutex::new(Vec::new());
/// Cargos de cada pessoa (ids; o base entra como 1, 2 ou 3), vindos da lista de membros.
static USER_ROLES: std::sync::Mutex<Vec<(Id, Vec<Id>)>> = std::sync::Mutex::new(Vec::new());

/// Ids dos cargos da pessoa, como a lista de membros trouxe (pode ser vazio). Quem ainda não veio
/// na lista cai no cargo base.
fn roles_of_user(id: Id, base: Role) -> Vec<Id> {
    USER_ROLES.lock().unwrap().iter().find(|(i, _)| *i == id).map(|(_, r)| r.clone()).unwrap_or_else(|| vec![base_role_id(base)])
}

/// Cores escolhidas pelas pessoas para foto e banner sem imagem (id → (foto, banner), "" = automática).
static COLORS: std::sync::Mutex<Vec<ProfileColors>> = std::sync::Mutex::new(Vec::new());

/// Cor da foto sem imagem: a escolhida pela pessoa ou a automática.
fn tint_of(id: Id) -> slint::Color {
    let chosen = COLORS.lock().unwrap().iter().find(|c| c.user_id == id).map(|c| c.avatar.clone());
    chosen.and_then(|h| parse_hex(&h)).unwrap_or_else(|| rgb(avatar_color(id)))
}

/// Cor do banner sem imagem: a escolhida ou um tom mais escuro da cor da foto.
fn banner_of(id: Id) -> slint::Color {
    let chosen = COLORS.lock().unwrap().iter().find(|c| c.user_id == id).map(|c| c.banner.clone());
    chosen.and_then(|h| parse_hex(&h)).unwrap_or_else(|| tint_of(id).darker(0.3))
}

/// Cor do nome da pessoa: a do cargo mais alto que ela tem (o app antigo só usava o cargo base).
fn role_color_for(id: Id, base: Role) -> slint::Color {
    let ids = roles_of_user(id, base);
    let roles = ALL_ROLES.lock().unwrap();
    color_hex_of(id == supreme_id(), &ids, &roles).and_then(|h| parse_hex(&h)).unwrap_or_else(|| role_color(base))
}

/// O Dono supremo pode ficar sem nenhum cargo: aí o nome dele usa a cor do cargo padrão (e acompanha
/// quando o padrão muda). Com algum cargo marcado, vale o mais alto, como para todo mundo.
fn color_hex_of(supreme: bool, ids: &[Id], roles: &[RoleDef]) -> Option<String> {
    if supreme && ids.is_empty() {
        return roles.iter().find(|r| r.is_default).map(|r| r.color.clone());
    }
    name_color_hex(ids, roles)
}

#[cfg(test)]
mod color_tests {
    #[test]
    fn supreme_without_roles_uses_the_default_role_color() {
        let role = |id, color: &str, is_default| {
            let r: novinho_proto::RoleDef = serde_json::from_value(serde_json::json!({
                "id": id, "name": "x", "color": color, "perms": [], "is_default": is_default
            }))
            .unwrap();
            r
        };
        let roles = [role(1, "#f0b232", false), role(3, "#10b981", true)];
        assert_eq!(super::color_hex_of(true, &[], &roles).as_deref(), Some("#10b981"));
        assert_eq!(super::color_hex_of(true, &[1], &roles).as_deref(), Some("#f0b232"));
        assert_eq!(super::color_hex_of(false, &[], &roles), None);
    }
}

/// Todos os cargos marcados na pessoa (inclusive Membro), do mais alto ao mais baixo.
pub(crate) fn roles_shown(id: Id, base: Role) -> Vec<RoleDef> {
    let ids = roles_of_user(id, base);
    let mut mine: Vec<RoleDef> = ALL_ROLES.lock().unwrap().iter().filter(|r| ids.contains(&r.id)).cloned().collect();
    mine.sort_by_key(|r| (r.position, r.id));
    mine
}

/// "Dono, Membro". Com a lista de cargos carregada e nada marcado, é "Sem cargo"; antes de a lista
/// chegar (ou servidor antigo), mostra o cargo principal.
pub(crate) fn role_line(names: Vec<String>, roles_loaded: bool, base: Role) -> String {
    match (names.is_empty(), roles_loaded) {
        (false, _) => names.join(", "),
        (true, true) => "Sem cargo".to_string(),
        (true, false) => role_label(base),
    }
}

/// Todos os cargos da pessoa, separados por virgula (Minha conta).
pub(crate) fn role_names_of_user(id: Id, base: Role) -> String {
    let loaded = !ALL_ROLES.lock().unwrap().is_empty();
    role_line(roles_shown(id, base).into_iter().map(|r| r.name).collect(), loaded, base)
}

/// Todos os cargos da pessoa (nome e cor), do mais alto ao mais baixo, repartidos em linhas
/// para o cartao de perfil (cada linha cabe nos ~268px uteis do cartao).
pub(crate) fn role_chip_rows(id: Id, base: Role) -> Vec<RoleChipRow> {
    let mut chips: Vec<(String, slint::Color)> =
        roles_shown(id, base).into_iter().map(|r| (r.name, parse_hex(&r.color).unwrap_or(rgb(0x94a3b8)))).collect();
    if chips.is_empty() {
        let loaded = !ALL_ROLES.lock().unwrap().is_empty();
        let color = if loaded { rgb(0x94a3b8) } else { role_color(base) };
        chips.push((role_line(Vec::new(), loaded, base), color));
    }
    let mut rows: Vec<Vec<RoleChip>> = Vec::new();
    let mut used = 0.0f32;
    for (name, color) in chips {
        let w = 32.0 + name.chars().count() as f32 * 7.5 + 6.0;
        if rows.is_empty() || used + w > 330.0 {
            rows.push(Vec::new());
            used = 0.0;
        }
        used += w;
        rows.last_mut().unwrap().push(RoleChip { name: name.into(), color });
    }
    rows.into_iter().map(|r| RoleChipRow { items: model(r) }).collect()
}

/// Quantas abas a janela de perfil de uma conta mostra (a ordem é a de `user-card.slint`):
/// as 4 de sempre, mais "Coroa" e "DM" quando valem.
pub(crate) fn card_tabs(crown: bool, dms: bool) -> i32 {
    4 + crown as i32 + dms as i32
}

/// O texto cita (@Nome) algum cargo que eu tenho e que está liberado para ser mencionado?
pub(crate) fn mentions_my_role(text: &str, me: &User) -> bool {
    if !text.contains('@') {
        return false;
    }
    let mine = roles_of_user(me.id, me.role);
    let names: Vec<String> =
        ALL_ROLES.lock().unwrap().iter().filter(|r| r.mentionable && mine.contains(&r.id)).map(|r| r.name.clone()).collect();
    names.iter().any(|n| extras::mentions(text, n))
}

/// Conta do Dono supremo (a primeira cadastrada; o servidor informa em /crown). 0 = desconhecida.
static SUPREME: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
fn supreme_id() -> Id {
    SUPREME.load(std::sync::atomic::Ordering::Relaxed)
}

/// Minha posição na hierarquia. O Dono supremo fica acima de todos (-1), até do cargo Dono (0).
fn my_rank_of(me: &User) -> i32 {
    if me.id == supreme_id() {
        -1
    } else {
        rank_of_user(me.id, me.role)
    }
}

/// A pessoa tem o cargo `r`? Cargos base contam pelo cargo principal ou pela marcação extra; Membro é de todos.
fn has_role(_u: &User, roles: &[Id], r: &RoleDef) -> bool {
    // Dono, Admin e Membro são marcações como as dos outros cargos (o servidor manda a lista toda)
    roles.contains(&r.id)
}

/// Eu posso mexer na conta `target`? Mesma regra do servidor: o Dono supremo mexe em todos, ninguém
/// mexe nele além dele mesmo, o Dono mexe em qualquer outra conta e os demais só em quem está abaixo.
fn i_manage(me: &User, target_id: Id, target_role: Role) -> bool {
    if target_id == supreme_id() {
        return me.id == supreme_id();
    }
    if me.id == supreme_id() {
        return true;
    }
    MY_RANK.load(std::sync::atomic::Ordering::Relaxed) < rank_of_user(target_id, target_role)
}

/// Posição do cargo mais alto da pessoa (0 = Dono; menor = mais poder).
fn rank_of_user(id: Id, base: Role) -> i32 {
    let ids = roles_of_user(id, base);
    let all = ALL_ROLES.lock().unwrap();
    all.iter().filter(|r| ids.contains(&r.id)).map(|r| r.position).min().unwrap_or(match base {
        Role::Owner => 0,
        Role::Admin => 1,
        Role::Member => 1_000_000,
    })
}

fn role_member_rows(users: &[AdminUser], rid: Id, q: &str, members: bool) -> Vec<RoleMember> {
    let q = q.to_lowercase();
    users
        .iter()
        .filter(|u| {
            let has = u.roles.contains(&rid);
            has == members
                && (q.is_empty() || u.user.display_name.to_lowercase().contains(&q) || u.user.username.to_lowercase().contains(&q))
        })
        .map(|u| RoleMember {
            username: u.user.username.clone().into(),
            name: u.user.display_name.clone().into(),
            initials: initials(&u.user.display_name).into(),
            tint: tint_of(u.user.id),
            name_color: role_color_for(u.user.id, u.user.role),
            photo: extras::photo_of(u.user.id).0,
            has_photo: extras::photo_of(u.user.id).1,
            removable: true,
        })
        .collect()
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
                        extras::play(Sound::Join);
                        let me2 = me.clone();
                        let _ = me.ui.upgrade_in_event_loop(move |w| {
                            w.set_in_voice(true);
                            w.set_voice_connecting(false);
                            // Aplica o que o usuário já tinha marcado no rodapé.
                            me2.voice_send(VoiceCmd::SetMuted(w.get_muted()));
                            me2.voice_send(VoiceCmd::SetDeafened(w.get_deafened()));
                            me2.voice_send(VoiceCmd::SetPttKey(me2.prefs.lock().unwrap().ptt_vk));
                            me2.voice_send(VoiceCmd::SetMasterVolume(me2.prefs.lock().unwrap().speaker_volume));
                            me2.voice_send(VoiceCmd::SetPtt(w.get_ptt()));
                            // trocou de canal já mutado por moderador: o motor continua sabendo
                            me2.voice_send(VoiceCmd::SetForced { mic: FORCED_MIC.load(Ordering::SeqCst), deaf: FORCED_DEAF.load(Ordering::SeqCst) });
                            me2.sync_silenced();
                            // pergunta na hora ao servidor: um mudo de moderador continua valendo ao voltar
                            let again = me2.clone();
                            thread::spawn(move || again.sync_voice());

                            for (peer, pct) in me2.prefs.lock().unwrap().volumes.clone() {
                                me2.voice_send(VoiceCmd::SetVolume { peer, pct });
                            }
                            for peer in me2.prefs.lock().unwrap().muted_peers.clone() {
                                me2.voice_send(VoiceCmd::SetVolume { peer, pct: 0 });
                            }
                        });
                    }
                    VoiceEvent::Left => {
                        extras::play(Sound::Leave);
                        extras::stop_mic_test(&me);
                        me.forget_forced();
                        let _ = me.ui.upgrade_in_event_loop(|w| {
                            w.set_in_voice(false);
                            w.set_voice_connecting(false);
                        });
                        me.clear_speaking();
                        me.tell_server_left_voice();
                    }
                    VoiceEvent::Peers(p) => {
                        {
                            let mut st = me.st.lock().unwrap();
                            st.speaking = p.iter().filter(|x| x.speaking).map(|x| x.name.clone()).collect();
                            st.live = p.iter().filter(|x| x.sharing).map(|x| x.name.clone()).collect();
                            st.peer_ids = p.iter().map(|x| (x.name.clone(), x.id.clone())).collect();
                            st.muted = p.iter().filter(|x| x.muted || x.deafened).map(|x| x.name.clone()).collect();
                            st.deaf = p.iter().filter(|x| x.deafened).map(|x| x.name.clone()).collect();
                            st.forced = p.iter().filter(|x| x.forced).map(|x| x.name.clone()).collect();
                            st.cams = p.iter().filter(|x| x.camera).map(|x| x.name.clone()).collect();
                        }
                        me.push_channels();
                    }
                    VoiceEvent::MicReady => {}
                    VoiceEvent::Devices { mic, speaker } => {
                        {
                            let mut st = me.st.lock().unwrap();
                            st.no_mic = !mic;
                            st.no_speaker = !speaker;
                        }
                        if !mic {
                            me.toast(false, "Nenhum microfone encontrado: você entrou só para ouvir.");
                        }
                    }
                    VoiceEvent::CameraStarted => {
                        let _ = me.ui.upgrade_in_event_loop(|w| w.global::<Call>().set_camera_on(true));
                    }
                    VoiceEvent::CameraStopped(why) => {
                        let _ = me.ui.upgrade_in_event_loop(|w| w.global::<Call>().set_camera_on(false));
                        if let Some(why) = why {
                            me.toast(false, format!("Câmera: {why}"));
                        }
                    }
                    VoiceEvent::CamFrames => me.apply_cam_frames(),
                    VoiceEvent::Cue(c) => extras::play(match c {
                        Cue::PeerJoined => Sound::PeerJoin,
                        Cue::PeerLeft => Sound::PeerLeave,
                        Cue::WatcherJoined => Sound::WatchStart,
                        Cue::WatcherLeft => Sound::WatchStop,
                    }),
                    VoiceEvent::ShareStarted => {
                        let _ = me.ui.upgrade_in_event_loop(|w| {
                            let s = w.global::<Share>();
                            s.set_sharing(true);
                            s.set_open(false);
                        });
                    }
                    VoiceEvent::ShareStopped(why) => {
                        let _ = me.ui.upgrade_in_event_loop(|w| {
                            let s = w.global::<Share>();
                            novinho_client_voice::viewer::set_self_view(false);
                            if s.get_watching() == w.get_username() {
                                s.set_watching(SharedString::new());
                                s.set_has_frame(false);
                            }
                            s.set_sharing(false);
                            s.set_current(SharedString::new());
                        });
                        if let Some(why) = why {
                            me.toast(false, why);
                        }
                    }
                    VoiceEvent::Watching { ok, .. } => {
                        if !ok {
                            let _ = me.ui.upgrade_in_event_loop(|w| {
                                let s = w.global::<Share>();
                                s.set_watching(SharedString::new());
                                s.set_has_frame(false);
                            });
                        }
                    }
                    VoiceEvent::FrameReady => {
                        if let Some(f) = novinho_client_voice::take_frame() {
                            let _ = me.ui.upgrade_in_event_loop(move |w| {
                                let mut buf = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::new(f.width, f.height);
                                buf.make_mut_bytes().copy_from_slice(&f.data);
                                let s = w.global::<Share>();
                                s.set_frame(slint::Image::from_rgba8(buf));
                                s.set_has_frame(true);
                            });
                        }
                    }
                    VoiceEvent::Error(e) => {
                        let _ = me.ui.upgrade_in_event_loop(move |w| {
                            w.set_status(e.into());
                            w.set_in_voice(false);
                            w.set_voice_connecting(false);
                        });
                        me.forget_forced();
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
        {
            let mut st = self.st.lock().unwrap();
            st.speaking.clear();
            st.live.clear();
            st.peer_ids.clear();
            st.muted.clear();
            st.deaf.clear();
            st.forced.clear();
            st.cams.clear();
            st.voice_channel = 0;
        }
        let _ = self.ui.upgrade_in_event_loop(|w| {
            let s = w.global::<Share>();
            s.set_sharing(false);
            s.set_current(SharedString::new());
            s.set_open(false);
            s.set_watching(SharedString::new());
            s.set_has_frame(false);
        });
        self.push_channels();
    }

    /// Heartbeat da call: repete ao servidor em que canal de voz estou e atualiza quem está em cada canal.
    fn sync_voice(&self) {
        let Some(api) = self.api() else { return };
        let (vc, guild, status) = {
            let s = self.st.lock().unwrap();
            (s.voice_channel, s.cur_guild, s.my_status.clone())
        };
        if vc != 0 {
            let _ = api.set_voice_state(Some(vc), Some(status));
        }
        if guild == 0 {
            return;
        }
        if let Ok(vs) = api.voice_states(guild) {
            self.drop_old_mutes(&vs);
            let changed = {
                let mut s = self.st.lock().unwrap();
                let key = |v: &[VoiceState]| {
                    let mut k: Vec<_> = v.iter().map(|x| {
                        let s = &x.status;
                        (x.channel_id, x.user.id, x.forced_mic, x.forced_deaf, s.self_mute, s.self_deaf, s.no_mic, s.no_speaker, s.watching.clone())
                    }).collect();
                    k.sort();
                    k
                };
                let changed = key(&s.voice_states) != key(&vs);
                if changed {
                    s.voice_states = vs;
                }
                changed
            };
            if changed {
                self.push_channels();
                self.want_avatars();
            }
            self.sync_forced();
        }
    }

    /// Aplica o que o SERVIDOR diz sobre mudo de moderador: silencio quem foi mutado e, se fui eu
    /// e o aviso se perdeu (reconexão), fico mudo mesmo assim.
    fn sync_forced(&self) {
        self.sync_silenced();
        let mine = {
            let s = self.st.lock().unwrap();
            let me = s.user.as_ref().map(|u| u.id);
            s.voice_states
                .iter()
                .find(|v| s.voice_channel != 0 && v.channel_id == s.voice_channel && Some(v.user.id) == me)
                .map(|v| (v.forced_mic, v.forced_deaf))
        };
        if let Some((mic, deaf)) = mine {
            if (mic, deaf) != (FORCED_MIC.load(Ordering::SeqCst), FORCED_DEAF.load(Ordering::SeqCst)) {
                self.apply_forced(mic, deaf);
            }
        }
    }

    /// Quem silenciei só para mim volta a ser ouvido se eu ou a pessoa ficamos mais de 5 minutos fora
    /// da call. `vs` tem que ter acabado de vir do servidor.
    fn drop_old_mutes(&self, vs: &[VoiceState]) {
        let Some(me) = self.st.lock().unwrap().user.as_ref().map(|u| u.id) else { return };
        let back: Vec<(String, u32)> = {
            let mut p = self.prefs.lock().unwrap();
            let before = p.muted_marks.clone();
            let Prefs { muted_peers, muted_marks, volumes, .. } = &mut *p;
            let gone = novinho_proto::drop_old_mutes(muted_peers.iter(), muted_marks, vs, me);
            for id in &gone {
                muted_peers.remove(id);
            }
            let back = gone.into_iter().map(|id| (id.clone(), volumes.get(&id).copied().unwrap_or(100))).collect();
            if p.muted_marks != before {
                save_prefs(&p);
            }
            back
        };
        for (peer, pct) in back {
            self.voice_send(VoiceCmd::SetVolume { peer, pct });
        }
    }

    fn sync_silenced(&self) {
        let map = {
            let s = self.st.lock().unwrap();
            desktop::silenced_in(&s.voice_states, s.voice_channel)
        };
        self.voice_send(VoiceCmd::SetSilenced(map));
    }

    /// Saí da call: os botões voltam a ser meus, como estavam antes do moderador. Quem diz se o mudo
    /// dele continua valendo na volta é o servidor (na chave da call).
    fn forget_forced(&self) {
        let (mic, deaf) = (FORCED_MIC.swap(false, Ordering::SeqCst), FORCED_DEAF.swap(false, Ordering::SeqCst));
        if !mic && !deaf {
            return;
        }
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let (muted, deafened) = *OWN_MUTE.lock().unwrap();
            w.set_deafened(deafened);
            w.set_muted(muted);
            c.voice_send(VoiceCmd::SetDeafened(deafened));
            c.voice_send(VoiceCmd::SetMuted(muted));
        });
    }

    /// Um moderador mutou ou liberou meu microfone / fone.
    fn apply_forced(&self, mic: bool, deaf: bool) {
        let (was_mic, was_deaf) = (FORCED_MIC.swap(mic, Ordering::SeqCst), FORCED_DEAF.swap(deaf, Ordering::SeqCst));
        self.voice_send(VoiceCmd::SetForced { mic, deaf });
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            if !was_mic && !was_deaf && (mic || deaf) {
                *OWN_MUTE.lock().unwrap() = (w.get_muted(), w.get_deafened());
            }
            // fone mutado = não ouve (e o mic vai junto); mic mutado = só o mic
            if deaf {
                w.set_deafened(true);
                w.set_muted(true);
                c.voice_send(VoiceCmd::SetDeafened(true));
                c.voice_send(VoiceCmd::SetMuted(true));
            } else if mic {
                w.set_muted(true);
                c.voice_send(VoiceCmd::SetMuted(true));
            }
            // liberou: devolve o que o moderador tinha tirado
            if was_deaf && !deaf {
                w.set_deafened(false);
                c.voice_send(VoiceCmd::SetDeafened(false));
            }
            if (was_mic || was_deaf) && !mic && !deaf {
                w.set_muted(false);
                c.voice_send(VoiceCmd::SetMuted(false));
            }
        });
        let notice = if deaf && !was_deaf {
            Some((false, "Um moderador mutou seu microfone e seu fone."))
        } else if mic && !was_mic && !deaf {
            Some((false, "Um moderador mutou seu microfone."))
        } else if !mic && !deaf && (was_mic || was_deaf) {
            Some((true, "Um moderador liberou seu áudio."))
        } else {
            None
        };
        if let Some((ok, text)) = notice {
            self.toast(ok, text);
            self.notify_if_away("Novinho", text);
        }
    }

    /// Sai da call sem esperar o motor de voz: limpa a tela, cancela uma entrada em andamento e avisa o servidor.
    fn abandon_voice(&self) {
        JOIN_SEQ.fetch_add(1, Ordering::SeqCst);
        let was_in = self.st.lock().unwrap().voice_channel != 0 || self.ui.upgrade().is_some_and(|w| w.get_in_voice());
        self.voice_send(VoiceCmd::Leave);
        if let Some(w) = self.ui.upgrade() {
            w.set_in_voice(false);
            w.set_voice_connecting(false);
            w.global::<Call>().set_open(false);
        }
        self.forget_forced();
        self.clear_speaking();
        if was_in {
            self.tell_server_left_voice();
        }
    }

    fn tell_server_left_voice(&self) {
        if let Some(api) = self.api() {
            thread::spawn(move || {
                let _ = api.set_voice_state(None, None);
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

    /// Link de convite recebido: traz a janela à frente. Sem login, abre o cadastro já preenchido.
    fn offer_invite(&self, code: String) {
        let _ = self.ui.upgrade_in_event_loop(|w| win::focus(w.window()));
        if self.api().is_some() {
            self.set_status("Esse link é para criar uma conta, e você já tem uma.");
            return;
        }
        let c = self.clone();
        thread::spawn(move || {
            let (tx, rx) = mpsc::channel();
            let _ = c.ui.upgrade_in_event_loop(move |w| {
                let _ = tx.send(w.get_server_url().to_string());
            });
            let base = rx.recv_timeout(Duration::from_secs(2)).unwrap_or_else(|_| DEFAULT_SERVER.into());
            match Api::new(&base, None).invite_preview(&code) {
                Ok(p) => {
                    let _ = c.ui.upgrade_in_event_loop(move |w| {
                        w.set_register_mode(true);
                        w.set_forgot_mode(false);
                        w.set_invite_text(code.into());
                        apply_invite_preview(&w, p);
                    });
                }
                Err(_) => c.set_error("Convite inválido ou expirado."),
            }
        });
    }

    fn api(&self) -> Option<Api> {
        self.st.lock().unwrap().api.clone()
    }

    /// Etapa 1 do cadastro: confere o código; válido abre a etapa 2, inválido mostra o erro e fica.
    fn check_invite(&self, base: String, code: String) {
        let code = code.trim().to_string();
        if code.is_empty() {
            self.set_error("Digite o código do convite.");
            return;
        }
        let _ = self.ui.upgrade_in_event_loop(|w| {
            w.set_busy(true);
            w.set_error("".into());
            w.set_info("".into());
        });
        let c = self.clone();
        thread::spawn(move || match Api::new(&base, None).invite_preview(&code) {
            Ok(p) => {
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    w.set_busy(false);
                    w.set_invite_text(code.into());
                    apply_invite_preview(&w, p);
                });
            }
            Err(_) => c.set_error("Convite inválido ou expirado."),
        });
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
        // A linha de status fica só para "Reconectando…"; qualquer outro texto vira aviso.
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            if s.is_empty() || s.starts_with("Reconect") {
                w.set_status(s.into());
            } else {
                w.set_status("".into());
                push_toast(&w, false, s);
            }
        });
    }

    /// Copia o estado para a UI (modelos são montados na thread da UI).
    fn push_sidebar(&self) {
        let (user, guilds, channels, cg, cc, direct) = {
            let s = self.st.lock().unwrap();
            let direct = s.dm.items.iter().find(|d| s.dm_view && d.user.id == s.dm_with).map(|d| style::nick(&d.user.username, &d.user.display_name));
            (s.user.clone(), s.guilds.clone(), s.channels.clone(), s.cur_guild, s.cur_channel, direct)
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let gname = guilds.iter().find(|g| g.id == cg).map(|g| g.name.clone()).unwrap_or_default();
            let cname = direct.unwrap_or_else(|| channels.iter().find(|c| c.id == cc).map(|c| c.name.clone()).unwrap_or_default());
            if let Some(u) = &user {
                let s = w.global::<Settings>();
                s.set_username(u.username.clone().into());
                s.set_display_name(u.display_name.clone().into());
                s.set_initials(initials(&u.display_name).into());
                s.set_tint(tint_of(u.id));
                s.set_banner_tint(banner_of(u.id));
                let mine = COLORS.lock().unwrap().iter().find(|c| c.user_id == u.id).cloned().unwrap_or_default();
                s.set_avatar_hex(mine.avatar.into());
                s.set_banner_hex(mine.banner.into());
                s.set_role_label(role_names_of_user(u.id, u.role).into());
                w.set_username(u.display_name.clone().into());
                w.set_my_initials(initials(&u.display_name).into());
                w.set_my_tint(tint_of(u.id));
            }
            w.set_current_guild(id_text(cg));
            if let Some(u) = &user {
                let (img, has) = extras::photo_of(u.id);
                w.set_my_photo(img.clone());
                w.set_my_has_photo(has);
                let s = w.global::<Settings>();
                s.set_photo(img);
                s.set_has_photo(has);
            }
            w.set_current_channel(id_text(cc));
            w.set_guild_initial(gname.chars().next().map(|c| c.to_uppercase().to_string()).unwrap_or_default().into());
            w.global::<Admin>().set_guild_name(gname.clone().into());
            w.set_guild_name(gname.into());
            w.set_channel_name(cname.into());
        });
        guildimg::refresh(self);
    }

    /// Categorias, canais e quem está em cada canal de voz.
    fn push_channels(&self) {
        let (cats, chans, mut vs, speaking, live, collapsed, vch, mut muted, mut deaf, mut forced) = {
            let s = self.st.lock().unwrap();
            (
                s.categories.clone(),
                s.channels.clone(),
                s.voice_states.clone(),
                s.speaking.clone(),
                s.live.clone(),
                s.collapsed.clone(),
                s.voice_channel,
                s.muted.clone(),
                s.deaf.clone(),
                s.forced.clone(),
            )
        };
        let unread_ids: HashSet<Id> = {
            let me = self.st.lock().unwrap().user.as_ref().map(|u| u.id).unwrap_or(0);
            let p = self.prefs.lock().unwrap();
            chans.iter().filter(|c| unread::is_unread(&p.last_read, me, c)).map(|c| c.id).collect()
        };
        let (ov_on, ov_corner, ov_opacity) = {
            let p = self.prefs.lock().unwrap();
            (p.overlay, p.overlay_corner, p.overlay_opacity)
        };
        // Na minha call vale o que o LiveKit diz (na hora); nas outras, o que o servidor repassa.
        for v in vs.iter_mut() {
            if vch != 0 && v.channel_id == vch {
                let (mic, fone) = site_mute(&v.status);
                if mic {
                    muted.insert(v.user.display_name.clone());
                }
                if fone {
                    deaf.insert(v.user.display_name.clone());
                }
                continue;
            }
            let name = v.user.display_name.clone();
            let s = &v.status;
            let set = |list: &mut HashSet<String>, on: bool| {
                if on {
                    list.insert(name.clone());
                } else {
                    list.remove(&name);
                }
            };
            set(&mut muted, s.self_mute || s.self_deaf || s.no_mic || v.forced_mic);
            set(&mut deaf, s.self_deaf || v.forced_deaf);
            set(&mut forced, v.forced_mic || v.forced_deaf);
        }
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let known: HashSet<Id> = cats.iter().map(|c| c.id).collect();
            let cat_of = |c: &Channel| c.category_id.filter(|id| known.contains(id)).unwrap_or(0);
            let mut items: Vec<CategoryItem> = Vec::new();
            // Canais fora de categoria ficam no topo, sem título (e por isso nunca recolhidos).
            if chans.iter().any(|c| cat_of(c) == 0) {
                items.push(CategoryItem { id: SharedString::new(), title: SharedString::new(), collapsed: false });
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
                        restricted: c.restricted,
                        unread: unread_ids.contains(&c.id),
                    })
                    .collect(),
            ));
            w.set_voice_users(model(
                vs.iter()
                    .map(|v| VoiceUserItem {
                        username: v.user.username.clone().into(),
                        role: role_label(v.user.role).into(),
                        channel_id: v.channel_id.to_string().into(),
                        name: style::nick(&v.user.username, &v.user.display_name).into(),
                        initials: initials(&style::nick(&v.user.username, &v.user.display_name)).into(),
                        tint: tint_of(v.user.id),
                        name_color: role_color_for(v.user.id, v.user.role),
                        speaking: speaking.contains(&v.user.display_name),
                        // na minha call vale o que a sala diz; nas outras, o que o app da pessoa avisou
                        live: live.contains(&v.user.display_name) || (v.status.sharing && v.channel_id != vch),
                        muted: muted.contains(&v.user.display_name),
                        deaf: deaf.contains(&v.user.display_name),
                        forced: forced.contains(&v.user.display_name),
                        watching: !v.status.watching.is_empty(),
                        no_mic: v.status.no_mic,
                        no_speaker: v.status.no_speaker,
                        plat: plat_icon(&v.status.platform),
                        photo: extras::photo_of(v.user.id).0,
                        has_photo: extras::photo_of(v.user.id).1,
                    })
                    .collect(),
            ));
            let call_users: Vec<CallUser> = vs
                .iter()
                .filter(|v| vch != 0 && v.channel_id == vch)
                .map(|v| CallUser {
                    username: v.user.username.clone().into(),
                    name: v.user.display_name.clone().into(),
                    initials: initials(&v.user.display_name).into(),
                    tint: tint_of(v.user.id),
                    name_color: role_color_for(v.user.id, v.user.role),
                    speaking: speaking.contains(&v.user.display_name),
                    live: live.contains(&v.user.display_name),
                    muted: muted.contains(&v.user.display_name),
                    deaf: deaf.contains(&v.user.display_name),
                    forced: forced.contains(&v.user.display_name),
                    watching: !v.status.watching.is_empty(),
                    no_mic: v.status.no_mic,
                    no_speaker: v.status.no_speaker,
                    plat: plat_icon(&v.status.platform),
                    photo: extras::photo_of(v.user.id).0,
                    has_photo: extras::photo_of(v.user.id).1,
                    banner: extras::image_of('b', v.user.id).unwrap_or_default(),
                    has_banner: extras::image_of('b', v.user.id).is_some(),
                    cam: extras::cam_of(&v.user.display_name).unwrap_or_default(),
                    has_cam: extras::cam_of(&v.user.display_name).is_some(),
                    screen: extras::screen_of(&v.user.display_name).unwrap_or_default(),
                    has_screen: extras::screen_of(&v.user.display_name).is_some(),
                })
                .collect();
            if let Some(o) = overlay::handle().and_then(|o| o.upgrade()) {
                let show = ov_on && !call_users.is_empty() && !quit::closing();
                o.set_users(model(call_users.clone()));
                overlay::apply(&o, show, ov_corner, ov_opacity);
            }
            // quem da minha call está com a transmissão que EU assisto aberta (o olho no topo)
            let share = w.global::<Share>();
            let target = share.get_watching();
            let viewers: Vec<SharedString> = vs
                .iter()
                .filter(|v| vch != 0 && v.channel_id == vch && !target.is_empty() && v.status.watching == target.as_str())
                .map(|v| v.user.display_name.clone().into())
                .collect();
            share.set_viewers(model(viewers));
            w.global::<Call>().set_users(model(call_users));
            desktop::check_cam_full(&w);
        });
    }

    /// Baixa quem pode ver o canal aberto e redesenha a lista de membros se mudou.
    fn refresh_viewers(&self) {
        let (Some(api), channel) = (self.api(), self.st.lock().unwrap().cur_channel) else { return };
        if channel == 0 {
            return;
        }
        let viewers = api.channel_viewers(channel).map(|v| v.into_iter().collect::<HashSet<Id>>());
        let changed = {
            let mut s = self.st.lock().unwrap();
            // o canal pode ter mudado enquanto a resposta vinha
            if s.cur_channel != channel {
                return;
            }
            let changed = s.viewers != viewers;
            s.viewers = viewers;
            changed
        };
        if changed {
            self.push_members();
        }
    }

    fn push_members(&self) {
        // presença, fotos e apelidos valem também para a lista de DMs
        self.push_dms();
        let members = self.st.lock().unwrap().members.clone();
        style::remember_names(members.iter().map(|m| (m.user.username.as_str(), m.user.display_name.as_str())));
        *USER_ROLES.lock().unwrap() = members.iter().map(|m| (m.user.id, m.roles.clone())).collect();
        // conta desativada não aparece na lista
        let members: Vec<MemberInfo> = members.into_iter().filter(|m| !m.disabled).collect();
        // canal privado: só aparece quem tem acesso a ele
        let members: Vec<MemberInfo> = match &self.st.lock().unwrap().viewers {
            Some(v) => members.into_iter().filter(|m| v.contains(&m.user.id)).collect(),
            None => members,
        };
        let all_roles = ALL_ROLES.lock().unwrap().clone();
        if let Some(me) = self.st.lock().unwrap().user.clone() {
            MY_RANK.store(my_rank_of(&me), std::sync::atomic::Ordering::Relaxed);
        }
        // a coroa vale para a conta do Dono supremo, seja qual for o nome de usuário dela hoje
        let supreme = members.iter().find(|m| m.user.id == supreme_id()).map(|m| m.user.username.clone()).unwrap_or_default();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            w.global::<Crown>().set_username(supreme.into());
            let mut items = Vec::new();
            for g in group_members(members, &all_roles) {
                items.push(MemberItem {
                    role: SharedString::new(),
                    header: format!("{} — {}", g.title, g.members.len()).into(),
                    username: SharedString::new(),
                    name: SharedString::new(),
                    initials: SharedString::new(),
                    tint: rgb(0),
                    name_color: rgb(0xffffff),
                    online: false,
                    photo: Default::default(),
                    has_photo: false,
                    plat: 0,
                });
                for m in g.members {
                    items.push(MemberItem {
                        role: role_label(m.user.role).into(),
                        header: SharedString::new(),
                        username: m.user.username.clone().into(),
                        name: style::nick(&m.user.username, &m.user.display_name).into(),
                        initials: initials(&style::nick(&m.user.username, &m.user.display_name)).into(),
                        tint: tint_of(m.user.id),
                        name_color: role_color_for(m.user.id, m.user.role),
                        online: m.online,
                        photo: extras::photo_of(m.user.id).0,
                        has_photo: extras::photo_of(m.user.id).1,
                        // ícone de onde está (celular / computador pelo site; app de PC sem ícone)
                        plat: if m.online { plat_icon(&m.platform) } else { 0 },
                    });
                }
            }
            // "7 membros · 4 online" na capa do servidor
            let people: Vec<&MemberItem> = items.iter().filter(|m| m.header.is_empty()).collect();
            w.set_member_total(people.len() as i32);
            w.set_member_online(people.iter().filter(|m| m.online).count() as i32);
            w.set_members(model(items));
        });
    }

    fn push_messages(&self) {
        self.follow_wallpaper();
        let (msgs, online, me_id, me_name, can_manage, me_user) = {
            let s = self.st.lock().unwrap();
            let online: HashSet<Id> = s.members.iter().filter(|m| m.online).map(|m| m.user.id).collect();
            let (id, name) = s.user.as_ref().map(|u| (u.id, u.username.clone())).unwrap_or_default();
            (s.messages.clone(), online, id, name, s.perms.contains("manage_messages") && !s.dm_view, s.user.clone())
        };
        let mut known: Vec<String> = self.st.lock().unwrap().members.iter().map(|m| m.user.username.clone()).collect();
        // cargos liberados para menção também ganham a etiqueta, com a borda na cor do cargo
        let roles: Vec<(String, slint::Color)> = ALL_ROLES
            .lock()
            .unwrap()
            .iter()
            .filter(|r| r.mentionable && !known.iter().any(|k| k.eq_ignore_ascii_case(&r.name)))
            .filter_map(|r| parse_hex(&r.color).map(|c| (r.name.clone(), c)))
            .collect();
        known.extend(roles.iter().map(|r| r.0.clone()));
        self.want_attachments(&msgs);
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let role_of = |label: &str| roles.iter().find(|r| label.strip_prefix('@').is_some_and(|n| n.to_lowercase() == r.0.to_lowercase())).map(|r| r.1);
            w.set_messages(model(
                msgs.iter()
                    .map(|m| {
                        let runs = richtext::parse(&m.content);
                        let fmt = runs.iter().any(|r| r.bold || r.italic || r.underline);
                        // cada pedaço leva junto a formatação (negrito, itálico, sublinhado)
                        let (parts, flags): (Vec<(String, extras::Seg)>, Vec<(bool, bool, bool)>) = if fmt {
                            let mut ps = Vec::new();
                            let mut fl = Vec::new();
                            for r in &runs {
                                for p in extras::split_mentions(&r.text, &known) {
                                    ps.push(p);
                                    fl.push((r.bold, r.italic, r.underline));
                                }
                            }
                            (ps, fl)
                        } else {
                            let ps = extras::split_mentions(&m.content, &known);
                            let n = ps.len();
                            (ps, vec![(false, false, false); n])
                        };
                        let mut item = MessageItem {
                        id: m.id.to_string().into(),
                        mention: extras::mentions_me(&m.content, &me_name) || me_user.as_ref().is_some_and(|u| mentions_my_role(&m.content, u)),
                        segs: model(parts.iter().zip(flags.iter()).map(|((t, kind), (b, i, u))| { let role = role_of(t).filter(|_| *kind == extras::Seg::Mention); MsgSeg { text: t.as_str().into(), mention: *kind == extras::Seg::Mention, link: *kind == extras::Seg::Link, bold: *b, italic: *i, underline: *u, person: *kind == extras::Seg::Mention && role.is_none() && extras::is_person_mention(t), role: role.is_some(), tint: role.unwrap_or_default() } }).collect::<Vec<_>>()),
                        fmt,
                        styled: if fmt { richtext::styled(&runs) } else { Default::default() },
                        rich: parts.iter().any(|p| p.1 != extras::Seg::Text),
                        links: model(parts.iter().filter(|p| p.1 == extras::Seg::Link).map(|p| slint::SharedString::from(p.0.as_str())).collect::<Vec<_>>()),
                        multiline: m.content.contains('\n'),
                        chips: model({
                            let mut seen: Vec<String> = Vec::new();
                            for (t, kind) in &parts {
                                if *kind == extras::Seg::Mention && !seen.iter().any(|x| x.eq_ignore_ascii_case(t)) {
                                    seen.push(t.clone());
                                }
                            }
                            seen.into_iter().map(|t| { let role = role_of(&t); MsgSeg { person: role.is_none() && extras::is_person_mention(&t), text: t.into(), mention: true, role: role.is_some(), tint: role.unwrap_or_default(), ..Default::default() } }).collect::<Vec<_>>()
                        }),
                        can_delete: can_manage || m.author.id == me_id,
                        mine: m.author.id == me_id,
                        edited: m.edited,
                        photo: extras::photo_of(m.author.id).0,
                        has_photo: extras::photo_of(m.author.id).1,
                        username: m.author.username.clone().into(),
                        role: role_label(m.author.role).into(),
                        online: online.contains(&m.author.id),
                        author: style::nick(&m.author.username, &m.author.display_name).into(),
                        text: m.content.clone().into(),
                        time: hhmm(m.created_at).into(),
                        initials: initials(&style::nick(&m.author.username, &m.author.display_name)).into(),
                        tint: tint_of(m.author.id),
                        name_color: role_color_for(m.author.id, m.author.role),
                            ..Default::default()
                        };
                        attach::fill_item(&mut item, &m.all_attachments());
                        msgx::fill_item(&mut item, m, me_id);
                        item
                    })
                    .collect(),
            ));
        });
    }

    /// Fui para um chat ou DM: a tela da call sai da frente (a transmissão vira a mini).
    fn leave_call_view(&self) {
        let _ = self.ui.upgrade_in_event_loop(|w| w.global::<Call>().set_open(false));
    }

    fn load_channel(&self, channel: Id) {
        let Some(api) = self.api() else { return };
        match api.messages(channel) {
            Ok(m) => {
                let switched = {
                    let mut s = self.st.lock().unwrap();
                    let switched = s.cur_channel != channel;
                    s.cur_channel = channel;
                    s.messages = m;
                    switched
                };
                if self.mark_read(channel) {
                    self.push_channels();
                }
                self.dm_entered(channel);
                // um anexo escolhido num canal nunca vai para outro
                if switched {
                    attach::clear_pending(self);
                    // a faixa de fixadas do canal anterior some até chegar a do novo
                    let _ = self.ui.upgrade_in_event_loop(|w| {
                        w.global::<MsgUi>().set_pins(model(Vec::<PinItem>::new()));
                        w.global::<MsgUi>().set_pin_idx(0);
                    });
                }
                self.push_sidebar();
                self.push_messages();
                if switched {
                    self.reload_pins();
                }
                self.refresh_viewers();
            }
            Err(e) => self.set_status(e),
        }
    }

    /// Alguém trocou o nome (ou o @): troca na hora em membros, mensagens, respostas, conversas
    /// diretas, call, no meu cartão e no perfil aberto, sem precisar reabrir nada.
    fn user_renamed(&self, user: User) {
        let id = user.id;
        let old_username = {
            let mut s = self.st.lock().unwrap();
            let old = s
                .members
                .iter()
                .find(|m| m.user.id == id)
                .map(|m| m.user.username.clone())
                .or_else(|| s.dm.items.iter().find(|d| d.user.id == id).map(|d| d.user.username.clone()))
                .unwrap_or_else(|| user.username.clone());
            let fix = |u: &mut User| {
                if u.id == id {
                    u.username = user.username.clone();
                    u.display_name = user.display_name.clone();
                }
            };
            for m in s.members.iter_mut() {
                fix(&mut m.user);
            }
            for m in s.messages.iter_mut() {
                fix(&mut m.author);
                if let Some(r) = m.reply_to.as_mut() {
                    if r.username == old {
                        r.username = user.username.clone();
                        r.author_name = user.display_name.clone();
                    }
                }
            }
            for v in s.voice_states.iter_mut() {
                fix(&mut v.user);
            }
            for d in s.dm.items.iter_mut() {
                fix(&mut d.user);
            }
            if let Some(me) = s.user.as_mut() {
                fix(me);
            }
            old
        };
        // (push_members também atualiza a lista de nomes usada nas menções e as conversas diretas)
        self.push_members();
        self.push_messages();
        self.push_sidebar();
        let name = style::nick(&user.username, &user.display_name);
        let (new_username, ini) = (user.username.clone(), initials(&name));
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            // cartão e perfil abertos dessa pessoa
            let k = w.global::<UserCard>();
            if k.get_username().as_str() == old_username {
                k.set_username(new_username.clone().into());
                k.set_name(name.clone().into());
                k.set_initials(ini.clone().into());
            }
            let p = w.global::<Profile>();
            if p.get_username().as_str() == old_username {
                p.set_username(new_username.into());
                p.set_name(name.into());
                p.set_initials(ini.into());
            }
        });
    }

    fn reload_members(&self) {
        let (Some(api), guild) = (self.api(), self.st.lock().unwrap().cur_guild) else { return };
        if guild == 0 {
            return;
        }
        if let Ok(m) = api.members(guild) {
            self.st.lock().unwrap().members = m;
            self.push_members();
            self.refresh_viewers();
            self.want_avatars();
        }
    }

    fn load_guild(&self, guild: Id) {
        let Some(api) = self.api() else { return };
        match api.channels(guild) {
            Ok(ch) => {
                let first_text = ch.iter().find(|c| c.kind == ChannelKind::Text).map(|c| c.id);
                let cats = api.categories(guild).unwrap_or_default();
                let members = api.members(guild).unwrap_or_default();
                let vs = api.voice_states(guild);
                {
                    let mut s = self.st.lock().unwrap();
                    let vs = fresh_or_keep(vs, if s.cur_guild == guild { std::mem::take(&mut s.voice_states) } else { Vec::new() });
                    s.cur_guild = guild;

                    s.channels = ch;
                    s.categories = cats;
                    s.members = members;
                    s.voice_states = vs;
                    // na aba "DM's" a conversa continua aberta
                    if !s.dm_view {
                        s.cur_channel = 0;
                        s.messages.clear();
                    }
                }
                if !self.st.lock().unwrap().dm_view {
                    attach::clear_pending(self);
                }
                self.push_sidebar();
                self.baseline_reads();
                self.push_channels();
                self.push_members();
                self.push_messages();
                self.want_avatars();
                let my_id = self.st.lock().unwrap().user.as_ref().map(|u| u.id).unwrap_or(0);
                self.profile_changed(my_id);
                let direct = {
                    let s = self.st.lock().unwrap();
                    s.dm_view.then_some(s.cur_channel)
                };
                match direct {
                    Some(0) => {}
                    Some(c) => self.load_channel(c),
                    None => {
                        if let Some(c) = first_text {
                            self.load_channel(c);
                        }
                    }
                }
            }
            Err(e) => self.set_status(e),
        }
    }

    /// Recarrega só a estrutura (canais, categorias, quem está na call), sem trocar de canal.
    fn reload_layout(&self, guild: Id) {
        let Some(api) = self.api() else { return };
        let (Ok(ch), Ok(cats)) = (api.channels(guild), api.categories(guild)) else { return };
        let vs = api.voice_states(guild);
        {
            let mut s = self.st.lock().unwrap();
            s.channels = ch;
            s.categories = cats;
            let old = std::mem::take(&mut s.voice_states);
            s.voice_states = fresh_or_keep(vs, old);
        }

        self.baseline_reads();
        self.push_channels();
        self.push_sidebar();
        self.sync_forced();
        self.refresh_viewers();
        // painel aberto na aba Canais: mostra o nome novo
        if self.tab_allowed(5) {
            let c = self.clone();
            let _ = self.ui.upgrade_in_event_loop(move |w| {
                if w.global::<Admin>().get_tab() == 5 {
                    if let Some(api) = c.api() {
                        let c = c.clone();
                        thread::spawn(move || c.admin_load(&api, 5));
                    }
                }
            });
        }
    }

    /// Recarrega o servidor (único) e seus canais/membros.
    fn reload_all(&self) {
        let Some(api) = self.api() else { return };
        match api.guilds() {
            Ok(gs) => {
                let cur = self.st.lock().unwrap().cur_guild;
                let target = gs.iter().find(|g| g.id == cur).or(gs.first()).map(|g| g.id);
                self.st.lock().unwrap().guilds = gs;
                self.load_colors();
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
    /// Busca as permissões efetivas e liga/desliga os botões administrativos.
    fn refresh_perms(&self) {
        let Some(api) = self.api() else { return };
        self.load_base_roles(&api);
        let perms = api.my_perms();
        // sem resposta do servidor não se tira nada de ninguém
        let known = perms.is_ok();
        let list = perms.unwrap_or_default();
        self.st.lock().unwrap().perms = list.iter().cloned().collect();
        self.reload_dms();
        self.push_messages();
        self.apply_wallpaper();
        let owner = self.st.lock().unwrap().user.as_ref().is_some_and(|u| u.role == Role::Owner);
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let has = |k: &str| list.iter().any(|p| p == k);
            let p = w.global::<Perms>();
            p.set_owner(owner);
            p.set_panel(has("admin_panel"));
            p.set_server(has("edit_server"));
            p.set_channels(has("manage_channels"));
            p.set_invites(has("create_invites"));
            p.set_revoke(has("revoke_invites"));
            p.set_edit_users(has("edit_users"));
            p.set_disable_users(has("disable_users"));
            p.set_delete_users(has("delete_users"));
            p.set_roles(has("manage_roles"));
            p.set_logs(has("view_logs"));
            p.set_move_members(has("move_members"));
            p.set_messages(has("manage_messages"));
            w.global::<Settings>().set_is_staff(has("admin_panel"));
            w.global::<Settings>().set_vip_themes(has("vip_themes"));
            w.global::<Settings>().set_vip_colors(has("vip_colors"));
            w.global::<Settings>().set_vip_corners(has("vip_corners"));
            w.global::<Settings>().set_vip_font(has("vip_font"));
            w.global::<Settings>().set_vip_frame(has("vip_frame"));
            w.global::<Settings>().set_vip_sounds(has("vip_sounds"));
            w.global::<Settings>().set_vip_layout(has("vip_layout"));
            w.global::<Settings>().set_vip_known(known);
        });
        let this = self.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| enforce_vip(&this, &w));
        // abas do painel que o cargo libera
        let this = self.clone();
        let perms = self.st.lock().unwrap().perms.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let (order, hidden) = {
                let p = this.prefs.lock().unwrap();
                (p.admin_tab_order.clone(), p.admin_tab_hidden.clone())
            };
            set_tabs(&w.global::<Admin>(), build_tabs(&order, &hidden, &perms));
        });
    }

    /// Baixa nome e cor dos cargos base e atualiza a interface.
    fn load_base_roles(&self, api: &Api) {
        let Ok(list) = api.base_roles() else { return };
        // lista completa (ordem, separar, mencionar); servidor antigo não tem: fica só com os base
        *ALL_ROLES.lock().unwrap() = api.all_roles().unwrap_or_else(|_| list.clone());
        let mut names: Vec<String> = ["Dono", "Admin", "Membro"].iter().map(|s| s.to_string()).collect();
        let mut colors: Vec<slint::Color> = vec![rgb(0xf0b232), rgb(0x8b5cf6), rgb(0x94a3b8)];
        {
            let mut b = BASE_ROLES.lock().unwrap();
            for r in &list {
                let i = match r.base.as_str() {
                    "owner" => 0,
                    "admin" => 1,
                    "member" => 2,
                    _ => continue,
                };
                names[i] = r.name.clone();
                colors[i] = parse_hex(&r.color).unwrap_or(colors[i]);
                b[i] = (r.name.clone(), r.color.clone());
            }
        }
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let a = w.global::<Admin>();
            a.set_base_names(model(names.into_iter().map(SharedString::from).collect()));
            a.set_base_colors(model(colors));
        });
        // ícone do Dono supremo (servidor antigo não tem: fica com a coroa depois do nome)
        let crown = api.crown().unwrap_or(CrownDto { user_id: 0, icon: "crown".into(), pos: "after".into() });
        SUPREME.store(crown.user_id, std::sync::atomic::Ordering::Relaxed);
        let i_am_supreme = self.st.lock().unwrap().user.as_ref().map(|u| u.id) == Some(crown.user_id);
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            // Melhorias: Destino, Prompt e "Pedir" só para o Dono supremo
            w.global::<Improve>().set_supreme(i_am_supreme);
            let c = w.global::<Crown>();
            c.set_icon(crown.icon.into());
            c.set_pos(if crown.pos.is_empty() { "after".into() } else { crown.pos.into() });
        });
        style::load_frames(self, api);
        self.push_members();
        self.push_channels();
    }

    fn close_modal(&self) {
        let _ = self.ui.upgrade_in_event_loop(|w| {
            w.set_srv_busy(false);
            w.set_modal(0);
        });
    }

    /// Começa um salvamento das janelas do servidor; `false` se já há um em andamento (clique duplo
    /// ou Enter repetido). Só na thread da interface.
    fn begin_save(&self) -> bool {
        let Some(w) = self.ui.upgrade() else { return false };
        if w.get_srv_busy() {
            return false;
        }
        w.set_srv_busy(true);
        true
    }

    /// Aviso de ação administrativa: no painel (Admin.msg) e na linha de status da janela.
    fn notify(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        self.toast(ok, msg);
    }

    /// Aviso no canto inferior direito (qualquer thread).
    fn toast(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| push_toast(&w, ok, msg));
    }

    fn refresh_my_email(&self) {
        let Some(api) = self.api() else { return };
        let email = api.my_email().ok().flatten().unwrap_or_default();
        let _ = self.ui.upgrade_in_event_loop(move |w| w.global::<Settings>().set_email(email.into()));
    }

    fn enter(&self, api: Api, user: User) {
        let gen = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let look = load_look(&user.username);
        let _ = self.ui.upgrade_in_event_loop(move |w| apply_look(&w, &look));
        {
            let mut s = self.st.lock().unwrap();
            *s = State::default();
            s.api = Some(api.clone());
            let name = user.username.clone();
            s.user = Some(user);
            drop(s);
            let c = self.clone();
            let _ = self.ui.upgrade_in_event_loop(move |w| {
                style::set_account(&w, &name);
                sync::start(&c, name.clone(), gen);
            });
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
            ctx.load_my_bio();
            ctx.refresh_perms();
            security::refresh(&ctx);
            remote::refresh(&ctx);

            ctx.reload_all();
            let mut beat = 0u32;
            loop {
                if ctx.generation.load(Ordering::SeqCst) != gen {
                    return; // logout: descarta rx, a thread do gateway encerra sozinha
                }
                match rx.recv_timeout(Duration::from_secs(1)) {
                    Ok(GatewayMsg::Event(ev)) => ctx.on_event(ev),
                    Ok(GatewayMsg::Disconnected) => {
                        ctx.set_status("Reconectando…");
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => {
                        // a cada ~8 s: reafirma onde estou na call e confere quem está nela, para a lista
                        // nunca ficar errada (queda curta de rede, aviso perdido)
                        beat += 1;
                        if beat % 8 == 0 {
                            ctx.sync_voice();
                        }
                    }
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
            }
        });
    }

    fn on_event(&self, ev: Event) {
        match ev {
            // Ready chega a cada (re)conexão: ressincroniza o que pode ter se perdido.
            Event::Ready { .. } => {
                // Reconectou: reafirma ao servidor em que call estou (senão some da lista dos outros).
                let (vc, status) = {
                    let s = self.st.lock().unwrap();
                    (s.voice_channel, s.my_status.clone())
                };
                if vc != 0 {
                    if let Some(api) = self.api() {
                        let _ = api.set_voice_state(Some(vc), Some(status));
                    }
                }
                self.refresh_perms();
                security::refresh(self);
                self.reload_all();
            }
            Event::DmChanged => {
                let c = self.clone();
                thread::spawn(move || c.dm_changed());
            }
            Event::Typing { channel_id, user } => typing::arrived(channel_id, &user),
            Event::MessageCreate(m) => {
                typing::stopped(m.channel_id, m.author.id);
                // conversa que ainda não estava na minha lista (primeira mensagem de alguém)
                let unknown = !self.st.lock().unwrap().channels.iter().any(|c| c.id == m.channel_id) && !self.is_dm(m.channel_id);
                if unknown {
                    self.reload_dms();
                }
                if !self.st.lock().unwrap().messages.iter().any(|x| x.id == m.id) {
                    self.notify_message(&m);
                }
                let (channel, id) = (m.channel_id, m.id);
                let mine = self.st.lock().unwrap().user.as_ref().is_some_and(|u| u.id == m.author.id);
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
                if self.is_dm(channel) {
                    self.dm_arrived(channel, id, mine);
                } else {
                    self.message_arrived(channel, id, mine);
                }
            }
            Event::MessageDelete { channel_id, message_id, .. } => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    let before = s.messages.len();
                    if channel_id == s.cur_channel {
                        s.messages.retain(|x| x.id != message_id);
                    }
                    // quem respondeu a ela passa a mostrar que foi apagada
                    let mut quoted = false;
                    for r in s.messages.iter_mut().filter_map(|x| x.reply_to.as_mut()).filter(|r| r.id == message_id) {
                        r.missing = true;
                        r.snippet.clear();
                        quoted = true;
                    }
                    s.messages.len() != before || quoted
                };
                if changed {
                    self.push_messages();
                }
            }
            Event::MessageUpdate(m) => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    // as citações dessa mensagem mostram o texto novo
                    let file = m.all_attachments().first().map(|a| a.name.clone());
                    let snippet = novinho_proto::reply_snippet(&m.content, file.as_deref());
                    let mut quoted = false;
                    for r in s.messages.iter_mut().filter_map(|x| x.reply_to.as_mut()).filter(|r| r.id == m.id) {
                        r.snippet = snippet.clone();
                        r.edited = m.edited;
                        quoted = true;
                    }
                    match s.messages.iter_mut().find(|x| x.id == m.id) {
                        Some(x) => {
                            x.content = m.content;
                            x.edited = m.edited;
                            x.attachment = m.attachment;
                            x.attachments = m.attachments;
                            true
                        }
                        None => quoted,
                    }
                };
                if changed {
                    self.push_messages();
                }
            }
            Event::MessageMeta { channel_id, message_id, reactions, pinned, .. } => self.apply_meta(channel_id, message_id, reactions, pinned),
            Event::ProfileUpdate { user_id } => self.profile_changed(user_id),
            Event::UserRenamed { user } => self.user_renamed(user),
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
            Event::ChannelUpdate(c) => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    match s.channels.iter_mut().find(|x| x.id == c.id) {
                        Some(x) => {
                            // o aviso de canal renomeado não traz estes dois
                            let (restricted, last) = (x.restricted, x.last_message_id);
                            *x = c;
                            x.restricted = restricted;
                            x.last_message_id = last;
                            true
                        }
                        None => false,
                    }
                };
                if changed {
                    self.push_channels();
                    self.push_sidebar();
                }
            }
            Event::LayoutChanged { guild_id } => {
                if guild_id == self.st.lock().unwrap().cur_guild {
                    self.reload_layout(guild_id);
                }
            }
            Event::RolesChanged { .. } => {
                // Cargos/permissões mudaram: atualiza minhas permissões (painel de admin),
                // meu cargo, a lista de membros e, se aberta, a aba de cargos.
                let c = self.clone();
                thread::spawn(move || {
                    let Some(api) = c.api() else { return };
                    if let Ok(me) = api.me() {
                        // um cargo novo pode passar a exigir o 2FA
                        security::apply(&c, &me);
                        c.st.lock().unwrap().user = Some(me.user);
                    }
                    c.refresh_perms();
                    c.reload_members();
                    c.push_sidebar();
                    // painel de administração aberto: recarrega a aba atual
                    let _ = c.ui.upgrade_in_event_loop(|w| {
                        let st = w.global::<Settings>();
                        if st.get_open() && st.get_page() == 4 && w.global::<Perms>().get_panel() {
                            let a = w.global::<Admin>();
                            a.invoke_load(a.get_tab());
                        }
                    });
                });
            }
            Event::RemoteRequest { session, from_name } => remote::requested(self, session, from_name),
            Event::RemotePinWanted { session } => remote::pin_wanted(self, session),
            Event::RemoteAnswer { session, accepted, url, token } => remote::answered(self, session, accepted, url, token),
            Event::RemoteEnded { session } => remote::ended(self, session),
            Event::RemoteAccessChanged => remote::refresh(self),
            Event::VoiceForce { channel_id } => match channel_id {
                None => {
                    self.voice_send(VoiceCmd::Leave);
                    self.toast(false, "Você foi desconectado da call por um moderador.");
                    self.notify_if_away("Novinho", "Você foi desconectado da call por um moderador.");
                }
                Some(id) => {
                    let _ = self.ui.upgrade_in_event_loop(move |w| w.invoke_select_channel(id.to_string().into()));
                    self.toast(true, "Você foi movido para outro canal de voz.");
                    self.notify_if_away("Novinho", "Você foi movido para outro canal de voz.");
                }
            },
            Event::VoiceMuteForce { mic, deaf } => self.apply_forced(mic, deaf),

            Event::SessionEnded => {
                let c = self.clone();
                let _ = slint::invoke_from_event_loop(move || {
                    // eu mesmo saí da conta: o aviso do servidor chega depois e não é erro
                    if !c.ui.upgrade().is_some_and(|w| w.get_logged_in()) {
                        return;
                    }
                    c.logout();
                    if let Some(w) = c.ui.upgrade() {
                        w.set_error("Sua sessão foi encerrada. Entre de novo; se não conseguir, fale com um administrador.".into());
                    }
                });
            }
            Event::ChannelDelete { guild_id, channel_id } => {
                let (changed, was_current, next_text) = {
                    let mut s = self.st.lock().unwrap();
                    if guild_id != s.cur_guild {
                        (false, false, None)
                    } else {
                        let before = s.channels.len();
                        s.channels.retain(|x| x.id != channel_id);
                        s.voice_states.retain(|v| v.channel_id != channel_id);
                        let was = s.cur_channel == channel_id;
                        if was {
                            s.cur_channel = 0;
                            s.messages.clear();
                            // `clear_pending` não usa esta trava
                            attach::clear_pending(self);
                        }
                        let next = s.channels.iter().find(|c| c.kind == ChannelKind::Text).map(|c| c.id);
                        (s.channels.len() != before, was, next)
                    }
                };
                if changed {
                    self.push_channels();
                    self.push_sidebar();
                    if was_current {
                        self.push_messages();
                        if let Some(c) = next_text {
                            self.load_channel(c);
                        }
                    }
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
            Event::PresenceUpdate { user_id, online, platform } => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    match s.members.iter_mut().find(|m| m.user.id == user_id) {
                        Some(m) if m.online != online || m.platform != platform => {
                            m.online = online;
                            m.platform = platform;
                            true
                        }
                        _ => false,
                    }
                };
                if changed {
                    self.push_members();
                }
            }
            Event::VoiceUpdate { guild_id, channel_id, user, status } => {
                let who = user.id;
                let mut entered = false;
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    if guild_id == s.cur_guild {
                        // o mudo de moderador acompanha a pessoa quando ela muda de canal
                        let (forced_mic, forced_deaf) = s
                            .voice_states
                            .iter()
                            .find(|v| v.user.id == user.id)
                            .map(|v| (v.forced_mic, v.forced_deaf))
                            .unwrap_or_default();
                        // a lista fica na ordem de entrada: quem só mudou de estado não sai do lugar
                        let at = s.voice_states.iter().position(|v| v.user.id == user.id);
                        entered = at.is_none() && channel_id.is_some();
                        match (at, channel_id) {
                            (Some(i), Some(channel_id)) if s.voice_states[i].channel_id == channel_id => {
                                s.voice_states[i] = VoiceState { channel_id, user, forced_mic, forced_deaf, status, since: 0 };
                            }
                            _ => {
                                s.voice_states.retain(|v| v.user.id != user.id);
                                if let Some(channel_id) = channel_id {
                                    s.voice_states.push(VoiceState { channel_id, user, forced_mic, forced_deaf, status, since: 0 });
                                }
                            }
                        }

                        true
                    } else {
                        false
                    }
                };
                // voltou alguém que silenciei só para mim: pergunta ao servidor se ainda vale
                if entered && self.prefs.lock().unwrap().muted_peers.contains(&who.to_string()) {
                    let c = self.clone();
                    thread::spawn(move || c.sync_voice());
                }
                if changed {
                    self.push_channels();
                    self.sync_silenced();
                    // banner de quem entrou na call (fundo do quadrado)
                    self.want_avatars();
                }
            }
            Event::GuildUpdate(g) => {
                {
                    let mut s = self.st.lock().unwrap();
                    match s.guilds.iter_mut().find(|x| x.id == g.id) {
                        Some(x) => *x = g,
                        None => s.guilds.push(g),
                    }
                }
                self.push_sidebar();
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
    // reaberto como administrador pelo acesso remoto: não é um link
    let arg = if remote::startup_args() { String::new() } else { arg };
    // Reiniciado por uma atualização: espera o processo antigo fechar (senão ele "ganha" a instância única).
    wait_for_old_instance();
    if let Ok(exe) = std::env::current_exe() {
        novinho_client_core::update::cleanup_old(&exe);
    }
    let Some(ipc_rx) = ipc::claim(&arg) else { return Ok(()) };
    win::refresh_shortcuts();
    uninstall_entry::refresh();
    ipc::register_protocol();

    // Renderer por software: desenha na CPU, sem disputar a GPU com o jogo.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;

    let window = MainWindow::new()?;
    // seletor de cor próprio: texto "#rrggbb" <-> cor (código incompleto vira transparente / "")
    window.global::<ColorUtil>().on_parse(|s| parse_hex(&s).unwrap_or(slint::Color::from_argb_u8(0, 0, 0, 0)));
    window.global::<ColorUtil>().on_hex(|c| if c.alpha() == 0 { SharedString::new() } else { color_hex(c).into() });
    overlay::init();
    overlay::keep_on_top();
    window.set_app_version(format!("v{}", novinho_client_core::update::CURRENT_VERSION).into());
    {
        let w = window.as_weak();
        window.on_open_link(|text| {
            if let Some(url) = extras::first_url(&text) {
                extras::open_url(&url);
            }
        });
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
    }
    let ctx = Ctx {
        ui: window.as_weak(),
        st: Arc::new(Mutex::new(State::default())),
        generation: Arc::new(AtomicU64::new(0)),
        voice: Arc::new(Mutex::new(None)),
        prefs: Arc::new(Mutex::new(load_prefs())),
    };
    {
        let p = ctx.prefs.lock().unwrap().clone();
        window.set_ptt(p.ptt);
        window.global::<Settings>().set_ptt_key_name(keys::chord_name(p.ptt_vk).into());
        window.global::<Settings>().set_overlay_on(p.overlay);
        extras::init_hotkey_names(&window, &p);
        window.global::<Settings>().set_mic_volume(p.mic_volume.min(200) as i32);
        window.global::<Settings>().set_speaker_volume(p.speaker_volume.min(300) as i32);
        novinho_client_voice::set_mic_gain(p.mic_volume);
        window.global::<Settings>().set_overlay_corner(p.overlay_corner as i32);
        window.global::<Settings>().set_overlay_opacity(p.overlay_opacity.min(100) as i32);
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

    quit::wire(&window, &ctx);

    // Sessão salva: tenta entrar direto.
    if let Some(saved) = load_session() {
        window.set_server_url(saved.server.clone().into());
        window.set_busy(true);
        let c = ctx.clone();
        thread::spawn(move || {
            let api = Api::new(&saved.server, Some(saved.token));
            // Servidor fora do ar / reiniciando não apaga o login salvo: tenta de novo por um tempo.
            let mut tries = 0;
            loop {
                match api.me() {
                    Ok(me) => {
                        c.enter(api, me.user.clone());
                        security::apply(&c, &me);
                        break;
                    }
                    Err(e) if e.starts_with("sem conexão") || e.starts_with("erro HTTP 5") => {
                        tries += 1;
                        if tries >= 10 {
                            c.set_error("Não consegui falar com o servidor. Seu login continua salvo; tente abrir de novo daqui a pouco.");
                            break;
                        }
                        thread::sleep(std::time::Duration::from_secs(3));
                    }
                    Err(_) => {
                        // sessão vencida ou recusada pelo servidor
                        clear_session();
                        c.set_error("");
                        break;
                    }
                }
            }
        });
    } else {
        window.set_server_url(default_server().into());
        // Aberto por um link de convite sem estar logado: convite de conta abre o cadastro.
        if let Some(code) = parse_invite_link(&arg) {
            ctx.offer_invite(code);
        }
    }

    {
        let c = ctx.clone();
        window.on_submit_auth(move |server, user, email, pass, invite, register, remember| {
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
                    api.register(&user, &email, &pass, &invite, remember)
                } else {
                    api.login(&user, &pass, remember)
                };
                match r {
                    Ok(auth) => security::handle_auth(&c, api, auth, remember),
                    Err(e) => c.set_error(e),
                }
            });
        });
    }

    {
        let c = ctx.clone();
        window.global::<Admin>().on_guild_image_pick(move |banner| guildimg::pick_and_upload(&c, banner));
        let c = ctx.clone();
        window.global::<Admin>().on_guild_image_remove(move |banner| guildimg::remove(&c, banner));
    }

    {
        let c = ctx.clone();
        window.on_check_invite(move |server, code| c.check_invite(server.to_string(), code.to_string()));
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
                // clique repetido no mesmo canal enquanto entra (ou já dentro): só mostra a call, sem entrar de novo
                if let Some(w) = c.ui.upgrade() {
                    if w.get_in_voice() && w.get_voice_channel_id() == id.to_string().as_str() {
                        w.global::<Call>().set_open(true);
                        return;
                    }
                    // entra na tela da call na hora; a conexão de verdade vem depois (mudo até lá)
                    w.set_voice_channel_name(name.clone().into());
                    w.set_voice_channel_id(id.to_string().into());
                    w.set_in_voice(true);
                    w.set_voice_connecting(true);
                    w.global::<Call>().set_open(true);
                }
                let seq = JOIN_SEQ.fetch_add(1, Ordering::SeqCst) + 1;
                c.set_status("");
                c.keep_pc_volume();

                let c = c.clone();
                thread::spawn(move || {
                    let Some(api) = c.api() else { return };
                    match api.voice_token(id) {
                        Ok(t) => {
                            // trocou de canal enquanto o token vinha: só vale o último clique
                            if JOIN_SEQ.load(Ordering::SeqCst) != seq {
                                return;
                            }
                            let n = name.clone();
                            let cid = id.to_string();
                            c.st.lock().unwrap().voice_channel = id;
                            let _ = c.ui.upgrade_in_event_loop(move |w| {
                                w.set_voice_channel_name(n.into());
                                w.set_voice_channel_id(cid.into());
                            });
                            c.push_channels();
                            let (mic, speaker) = {
                                let p = c.prefs.lock().unwrap();
                                (p.mic.clone(), p.speaker.clone())
                            };
                            c.voice().send(VoiceCmd::SetDevices { mic, speaker });
                            // voltei com o mudo de moderador ainda valendo: já entro mudo
                            let forced = (FORCED_MIC.load(Ordering::SeqCst), FORCED_DEAF.load(Ordering::SeqCst));
                            if (t.forced_mic || t.forced_deaf) && (t.forced_mic, t.forced_deaf) != forced {
                                c.apply_forced(t.forced_mic, t.forced_deaf);
                            }
                            c.voice().send(VoiceCmd::Join { url: t.url, token: t.token });
                            // garantia: 20 s depois ainda "Conectando" (o motor de voz travou), sai sozinho e avisa
                            let wd = c.clone();
                            thread::spawn(move || {
                                thread::sleep(std::time::Duration::from_secs(20));
                                if JOIN_SEQ.load(Ordering::SeqCst) != seq {
                                    return;
                                }
                                let wd2 = wd.clone();
                                let _ = wd.ui.upgrade_in_event_loop(move |w| {
                                    if w.get_voice_connecting() && JOIN_SEQ.load(Ordering::SeqCst) == seq {
                                        wd2.abandon_voice();
                                        w.set_status("Não foi possível conectar à call. Tente de novo.".into());
                                    }
                                });
                            });
                            let status = c.st.lock().unwrap().my_status.clone();
                            if let Err(e) = api.set_voice_state(Some(id), Some(status)) {
                                c.set_status(e);
                            }
                        }
                        Err(e) => {
                            if JOIN_SEQ.load(Ordering::SeqCst) == seq {
                                let _ = c.ui.upgrade_in_event_loop(|w| {
                                    w.set_in_voice(false);
                                    w.set_voice_connecting(false);
                                });
                            }
                            c.set_status(e)
                        }
                    }
                });
                return;
            }
            c.set_status("");
            c.leave_call_view();
            let c = c.clone();
            thread::spawn(move || c.load_channel(id));
        });
    }
    {
        let c = ctx.clone();
        window.on_send_message(move |text| {
            let text = extras::normalize_everyone(text.trim());
            let channel = c.st.lock().unwrap().cur_channel;
            if channel == 0 || c.send_pending(channel, text.clone()) || text.is_empty() {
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
        // Configurações do servidor (dono/admin): renomear, criar categoria e canal.
        let c = ctx.clone();
        window.on_rename_guild(move |name| {
            let name = name.trim().to_string();
            let guild = c.st.lock().unwrap().cur_guild;
            if name.is_empty() {
                c.server_msg(false, "Escreva o nome do servidor.");
                return;
            }
            if guild == 0 || !c.begin_save() {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.rename_guild(guild, &name) {

                    Ok(g) => {
                        c.on_event(Event::GuildUpdate(g));
                        c.server_msg(true, "Nome atualizado.");
                    }
                    Err(e) => c.server_msg(false, e),
                }
            });
        });
        let c = ctx.clone();
        window.on_create_category(move |name| {
            let name = name.trim().to_string();
            let guild = c.st.lock().unwrap().cur_guild;
            if name.is_empty() {
                c.server_msg(false, "Escreva o nome da categoria.");
                return;
            }
            if guild == 0 || !c.begin_save() {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.create_category(guild, &name) {

                    Ok(cat) => {
                        c.on_event(Event::CategoryCreate(cat));
                        c.close_modal();
                        c.toast(true, "Categoria criada.");
                    }

                    Err(e) => c.server_msg(false, e),
                }
            });
        });
        let c = ctx.clone();
        window.on_mark_read(move |id| {
            if id.parse::<Id>().is_ok_and(|id| c.mark_read(id)) {
                c.push_channels();
            }
        });
        let c = ctx.clone();
        window.on_uncategorize(move |id| {
            let Ok(id) = id.parse::<Id>() else { return };
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                // posição alta: vai para o fim dos canais sem categoria
                if let Err(e) = api.move_channel(id, None, i32::MAX / 2) {
                    c.toast(false, e);
                }
            });
        });
        let c = ctx.clone();
        window.on_create_channel(move |name, voice, category| {
            let name = name.trim().to_string();
            let guild = c.st.lock().unwrap().cur_guild;
            if name.is_empty() {
                c.server_msg(false, "Escreva o nome do canal.");
                return;
            }
            if guild == 0 {
                return;
            }
            let category = category.parse::<Id>().ok();

            let kind = if voice { ChannelKind::Voice } else { ChannelKind::Text };
            if !c.begin_save() {
                return;
            }
            let c = c.clone();

            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.create_channel(guild, &name, kind, category) {
                    Ok(ch) => {
                        c.on_event(Event::ChannelCreate(ch));
                        c.close_modal();
                        c.toast(true, "Canal criado.");
                    }

                    Err(e) => c.server_msg(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_rename_channel(move |id, name| {
            let (Ok(id), name) = (id.parse::<Id>(), name.trim().to_string()) else { return };
            if name.is_empty() {
                c.server_msg(false, "Escreva o nome do canal.");
                return;
            }
            if !c.begin_save() {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.rename_channel(id, &name) {

                    Ok(ch) => {
                        c.on_event(Event::ChannelUpdate(ch));
                        c.close_modal();
                        c.toast(true, "Canal atualizado.");
                    }
                    Err(e) => c.server_msg(false, e),
                }
            });
        });
        let c = ctx.clone();
        window.on_rename_category(move |id, name| {
            let (Ok(id), name) = (id.parse::<Id>(), name.trim().to_string()) else { return };
            if name.is_empty() {
                c.server_msg(false, "Dê um nome à categoria.");
                return;
            }
            if !c.begin_save() {
                return;
            }
            let c = c.clone();

            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.rename_category(id, &name) {
                    Ok(()) => {
                        let guild = c.st.lock().unwrap().cur_guild;
                        c.reload_layout(guild);
                        c.close_modal();
                        c.toast(true, "Categoria atualizada.");
                    }
                    Err(e) => c.server_msg(false, e),
                }
            });
        });
        let c = ctx.clone();
        window.on_category_name(move |id| {
            let s = c.st.lock().unwrap();
            s.categories.iter().find(|x| x.id.to_string() == id.as_str()).map(|x| x.name.clone()).unwrap_or_default().into()
        });
    }

    dm::wire(&window, &ctx);
    wire_menus(&window, &ctx);
    window.global::<Toasts>().set_items(ModelRc::new(VecModel::<ToastItem>::default()));
    {
        let w = window.as_weak();
        window.global::<Toasts>().on_close(move |id| remove_toast(&w, id));
    }
    wire_drag(&window, &ctx);
    wire_role_members(&window, &ctx);
    wire_devices(&window, &ctx);
    wire_look(&window, &ctx);
    wire_crown(&window, &ctx);
    wire_settings(&window, &ctx);
    security::wire(&window, &ctx);
    wire_admin(&window, &ctx);
    extras::wire_profile(&window, &ctx);
    msgx::wire(&window, &ctx);
    {
        // 1 = volume do microfone (0 a 200), 2 = volume geral de saída (0 a 300)
        let c = ctx.clone();
        window.global::<Settings>().on_audio_volume_changed(move |which, v| {
            let pct = v.clamp(0, if which == 1 { 200 } else { 300 }) as u32;
            {
                let mut p = c.prefs.lock().unwrap();
                if which == 1 {
                    p.mic_volume = pct;
                } else {
                    p.speaker_volume = pct;
                }
                save_prefs(&p);
            }
            if which == 1 {
                novinho_client_voice::set_mic_gain(pct);
            } else {
                c.voice_send(VoiceCmd::SetMasterVolume(pct));
            }
        });
    }
    extras::start_banner_animation(&window, &ctx);
    guildimg::start_animation(&window);
    extras::wire_compose(&window, &ctx);
    typing::wire(&window, &ctx);
    richedit::wire(&window);
    devices::wire(&window, &ctx);
    extras::wire_mic_test(&window, &ctx);
    extras::wire_hotkeys(&window, &ctx);
    shortcuts::wire(&window, &ctx);
    improve::wire(&window, &ctx);
    style::wire(&window, &ctx);
    {
        let mut p = ctx.prefs.lock().unwrap();
        if !p.autostart_set && win::installed() && win::set_autostart(true) {
            p.autostart_set = true;
            save_prefs(&p);
        }
    }
    remote::wire(&window, &ctx);
    extras::wire_access(&window, &ctx);
    desktop::wire(&window, &ctx);
    attach::wire(&window, &ctx);
    gallery::wire(&window, &ctx);

    {
        let c = ctx.clone();
        window.on_edit_message(move |id, text| {
            let text = extras::normalize_everyone(text.trim());
            let Ok(mid) = id.parse::<Id>() else { return };
            let (channel, attachments) = {
                let s = c.st.lock().unwrap();
                (s.cur_channel, s.messages.iter().find(|m| m.id == mid).map(|m| m.all_attachments()).unwrap_or_default())
            };
            // com anexo, o texto pode ficar vazio
            if (text.is_empty() && attachments.is_empty()) || channel == 0 {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.edit_message(channel, mid, &text) {
                    Ok(()) => {
                        // o servidor também avisa pelo gateway; aplicar já deixa a tela instantânea
                        // solta a trava antes de avisar a tela: on_event tranca o mesmo dado (senão o app congela)
                        let me = c.st.lock().unwrap().user.clone();
                        if let Some(me) = me {
                            let mut m = Message { id: mid, channel_id: channel, guild_id: 0, author: me, content: text, created_at: 0, edited: true, attachment: None, attachments: Vec::new(), reply_to: None, reactions: Vec::new(), pinned: false };
                            m.set_attachments(attachments);
                            c.on_event(Event::MessageUpdate(m));
                        }
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.on_delete_message(move |id| {
            let Ok(mid) = id.parse::<Id>() else { return };
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                let (guild, channel) = {
                    let s = c.st.lock().unwrap();
                    (s.cur_guild, s.cur_channel)
                };
                match api.delete_message(channel, mid) {
                    Ok(()) => c.on_event(Event::MessageDelete { guild_id: guild, channel_id: channel, message_id: mid }),
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    {
        // sons do mic e do fone: ensurdecer muta o mic junto, então só toca o som do fone
        static LAST_DEAF: AtomicU64 = AtomicU64::new(0);
        fn now_ms() -> u64 {
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
        }
        let c = ctx.clone();
        window.on_set_muted(move |m| {
            // mutado por moderador: não deixa desmutar
            if !m && (FORCED_MIC.load(Ordering::SeqCst) || FORCED_DEAF.load(Ordering::SeqCst)) {
                c.toast(false, "Um moderador mutou seu microfone.");
                let _ = c.ui.upgrade_in_event_loop(|w| w.set_muted(true));
                c.voice_send(VoiceCmd::SetMuted(true));
                return;
            }
            if now_ms().saturating_sub(LAST_DEAF.load(Ordering::SeqCst)) > 250 {
                extras::play(if m { Sound::MicMute } else { Sound::MicUnmute });
            }
            c.voice_send(VoiceCmd::SetMuted(m));
        });
        let c = ctx.clone();
        window.on_set_deafened(move |d| {
            if !d && FORCED_DEAF.load(Ordering::SeqCst) {
                c.toast(false, "Um moderador mutou seu fone.");
                let _ = c.ui.upgrade_in_event_loop(|w| {
                    w.set_deafened(true);
                    w.set_muted(true);
                });
                c.voice_send(VoiceCmd::SetDeafened(true));
                c.voice_send(VoiceCmd::SetMuted(true));
                return;
            }
            LAST_DEAF.store(now_ms(), Ordering::SeqCst);
            extras::play(if d { Sound::DeafMute } else { Sound::DeafUnmute });
            c.voice_send(VoiceCmd::SetDeafened(d));
        });
        let c = ctx.clone();
        window.on_set_ptt(move |p| c.set_ptt_pref(p));
        let c = ctx.clone();
        window.on_leave_voice(move || {
            // ainda conectando: sai na hora na tela e no servidor (o motor só termina a tentativa depois)
            if c.ui.upgrade().is_some_and(|w| w.get_voice_connecting()) {
                c.abandon_voice();
            } else {
                c.voice_send(VoiceCmd::Leave);
            }
        });
    }
    wire_share(&window, &ctx);
    wire_volume(&window, &ctx);
    wire_call(&window);
    {
        let c = ctx.clone();
        window.global::<Call>().on_toggle_camera(move || {
            let on = c.ui.upgrade().map(|w| w.global::<Call>().get_camera_on()).unwrap_or(false);
            let camera = c.prefs.lock().unwrap().camera.clone();
            c.voice_send(if on { VoiceCmd::StopCamera } else { VoiceCmd::StartCamera(camera) });
        });
    }
    {
        let c = ctx.clone();
        window.on_logout(move || c.sign_out());
    }

    // A bolinha da barra de tarefas some quando a pessoa volta ao Novinho.
    let badge_timer = slint::Timer::default();
    {
        let c = ctx.clone();
        let w = window.as_weak();
        badge_timer.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
            if !win::app_in_front() {
                return;
            }
            if win::has_badge() {
                win::set_badge(false);
            }
            // voltou ao app com o canal aberto na frente: o que chegou nele está lido
            let Some(w) = w.upgrade() else { return };
            if !w.global::<Call>().get_open() {
                let current = c.st.lock().unwrap().cur_channel;
                if current != 0 && c.mark_read(current) {
                    c.push_channels();
                }
                c.dm_seen();
            }
        });
    }

    // Na call, avisa o servidor quando meu mudo / fone / transmissão assistida mudam: é assim que
    // os ícones aparecem para quem está fora da chamada.
    let status_timer = slint::Timer::default();
    {
        let w = window.as_weak();
        let c = ctx.clone();
        status_timer.start(slint::TimerMode::Repeated, Duration::from_millis(500), move || {
            let Some(w) = w.upgrade() else { return };
            let watching = w.global::<Share>().get_watching().to_string();
            let (vc, status) = {
                let mut s = c.st.lock().unwrap();
                let status = VoiceStatus {
                    self_mute: w.get_muted() || w.get_deafened(),
                    self_deaf: w.get_deafened(),
                    no_mic: s.no_mic,
                    no_speaker: s.no_speaker,
                    watching,
                    sharing: w.global::<Share>().get_sharing(),
                    // app de PC: fica vazio (sem ícone de plataforma)
                    platform: String::new(),
                };
                if s.voice_channel == 0 || s.my_status == status {
                    return;
                }
                s.my_status = status.clone();
                (s.voice_channel, status)
            };
            if let Some(api) = c.api() {
                thread::spawn(move || {
                    let _ = api.set_voice_state(Some(vc), Some(status));
                });
            }
        });
    }

    // Tema "automático": reavalia o tema do Windows de vez em quando (leitura barata do registro).
    let timer = slint::Timer::default();
    {
        let w = window.as_weak();
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(30), move || {
            if let Some(w) = w.upgrade() {
                let t = w.global::<Theme>();
                if t.get_mode() == 2 {
                    t.set_system_dark(system_is_dark());
                }
            }
        });
    }

    wire_update(&window, &ctx);
    // Abre onde estava da última vez (ou maximizado).
    // (a janela de verdade só existe quando o laço de eventos começa; por isso o adiamento)
    {
        let w = window.as_weak();
        let saved = ctx.prefs.lock().unwrap().win_place;
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(w) = w.upgrade() {
                // volta onde a janela estava; sem lugar salvo (ou monitor que sumiu), abre maximizada
                if !saved.is_some_and(|p| win::restore_place(w.window(), p)) {
                    w.window().set_maximized(true);
                }
            }
        });
    }
    {
        let w = window.as_weak();
        slint::Timer::single_shot(Duration::from_millis(300), move || {
            if let Some(w) = w.upgrade() {
                win::round_corners(w.window());
            }
        });
    }
    let ran = window.run();
    // com as janelas escondidas o laço de telas já acabou: espera a saída da call antes de o programa morrer
    quit::wait_leaving();
    ran
}

/// Se `NOVINHO_WAIT_PID` existe, espera esse processo terminar (no máximo 15 s).
fn wait_for_old_instance() {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    let waiting = std::env::var("NOVINHO_WAIT_PID").ok().or_else(|| std::env::args().find_map(|a| a.strip_prefix("--esperar=").map(str::to_string)));
    let Some(pid) = waiting.and_then(|v| v.parse::<u32>().ok()) else { return };
    std::env::remove_var("NOVINHO_WAIT_PID");
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, 15_000);
            CloseHandle(h);
        }
    }
}

/// Põe na tela a versão nova e o que ela traz.
fn show_release(u: &Update, r: &novinho_client_core::update::Release) {
    u.set_version(r.version.clone().into());
    let notes = r.notes.clone().unwrap_or_default();
    let mut rows = Vec::new();
    for (section, list) in [("Novidades", &notes.news), ("O que a gente consertou", &notes.fixes)] {
        for (i, n) in list.iter().enumerate() {
            let section = if i == 0 { section } else { "" };
            rows.push(PatchNote { section: section.into(), icon: n.icon as i32, title: n.title.as_str().into(), text: n.text.as_str().into() });
        }
    }
    u.set_intro(notes.intro.into());
    u.set_notes(model(rows));
}

/// Baixa a versão nova. Com `auto`, troca o exe e reabre o app sozinho assim que terminar.
fn do_update(w: Weak<MainWindow>, r: novinho_client_core::update::Release, auto: bool) {
    use novinho_client_core::update;
    let Ok(exe) = std::env::current_exe() else { return };
    let w0 = w.clone();
    let shown = r.clone();
    let _ = w0.upgrade_in_event_loop(move |w| {
        let u = w.global::<Update>();
        show_release(&u, &shown);
        u.set_state(2);
        u.set_progress(0);
    });
    thread::spawn(move || {
        let dest = update::staging_path(&exe);
        let w2 = w.clone();
        let mut last = 0u64;
        let res = update::download(&r, &dest, move |done, total| {
            let pct = if total > 0 { (done * 100 / total) as i32 } else { 0 };
            if pct as u64 != last {
                last = pct as u64;
                let _ = w2.upgrade_in_event_loop(move |w| w.global::<Update>().set_progress(pct));
            }
        });
        let ok = res.is_ok();
        let _ = w.upgrade_in_event_loop(move |w| {
            let u = w.global::<Update>();
            match res {
                Ok(()) => u.set_state(3),
                Err(e) => {
                    u.set_msg(e.into());
                    u.set_state(1);
                }
            }
            if ok && auto {
                u.invoke_restart();
            }
        });
    });
}

fn wire_update(window: &MainWindow, ctx: &Ctx) {
    use novinho_client_core::update;
    let rel: Arc<Mutex<Option<update::Release>>> = Arc::new(Mutex::new(None));
    let u = window.global::<Update>();
    u.set_current(format!("v{}", update::CURRENT_VERSION).into());
    // atualizar sozinho ao abrir: configuração guardada nas preferências
    u.set_auto(ctx.prefs.lock().unwrap().auto_update);
    {
        let c = ctx.clone();
        u.on_auto_changed(move |on| {
            let mut p = c.prefs.lock().unwrap();
            p.auto_update = on;
            save_prefs(&p);
        });
    }
    let prefs = ctx.prefs.clone();
    // Pop-up na hora: se da última vez já sabíamos de uma versão nova, mostra já ao abrir (a rede só confirma depois)
    {
        let (cached, auto) = {
            let p = prefs.lock().unwrap();
            (p.update_cache.clone(), p.auto_update)
        };
        if let Some(r) = update::pick_release(&cached, update::CURRENT_VERSION) {
            show_release(&u, &r);
            *rel.lock().unwrap() = Some(r);
            if !auto || cfg!(debug_assertions) {
                u.set_state(1);
                u.set_popup(true);
            }
        }
    }
    {
        let w = window.as_weak();
        u.on_dismiss(move || {
            if let Some(w) = w.upgrade() {
                w.global::<Update>().set_state(0);
            }
        });
    }
    {
        let (w, rel) = (window.as_weak(), rel.clone());
        u.on_apply(move || {
            let Some(r) = rel.lock().unwrap().clone() else { return };
            do_update(w.clone(), r, true);
        });
    }
    {
        let w = window.as_weak();
        u.on_restart(move || {
            let Ok(exe) = std::env::current_exe() else { return };
            match update::swap_in(&exe, &update::staging_path(&exe)) {
                Ok(_) => {
                    // reiniciar para atualizar também é fechar: sai da call antes
                    quit::leave_call_now(quit::LIMIT_ON_SHUTDOWN);
                    let _ = std::process::Command::new(&exe).env("NOVINHO_WAIT_PID", std::process::id().to_string()).spawn();
                    std::process::exit(0);
                }
                Err(e) => {
                    if let Some(w) = w.upgrade() {
                        let u = w.global::<Update>();
                        u.set_msg(e.into());
                        u.set_state(1);
                    }
                }
            }
        });
    }
    // Ao abrir o app já confere; com "Atualizar automaticamente" ligado, baixa e reabre sozinho (só nessa
    // primeira conferência). Em build de desenvolvimento (debug) nunca troca o exe sozinho.
    // Com o app já aberto: confere a cada 5 min e também quando a janela volta ao foco (no máximo 1x por minuto).
    // Versão nova sempre aparece no pop-up (mesmo com "Atualizar automaticamente" ligado); o automático só vale
    // ao fechar e abrir o app. Pop-up dispensado não volta para a mesma versão; em call só aparece a faixa.
    let (wake_tx, wake_rx) = mpsc::channel::<()>();
    {
        let was_active = std::cell::Cell::new(true);
        let timer = slint::Timer::default();
        timer.start(slint::TimerMode::Repeated, Duration::from_secs(2), move || {
            let now = win::app_in_front();
            if now && !was_active.get() {
                let _ = wake_tx.send(());
            }
            was_active.set(now);
        });
        std::mem::forget(timer);
    }
    let w = window.as_weak();
    thread::spawn(move || {
        let mut first = true;
        // versão que o pop-up de abertura (vindo do cache) já mostrou
        let mut popped: Option<String> = {
            let p = prefs.lock().unwrap();
            update::pick_release(&p.update_cache, update::CURRENT_VERSION).filter(|_| !p.auto_update || cfg!(debug_assertions)).map(|r| r.version)
        };
        let mut last_check;
        loop {
            last_check = Some(std::time::Instant::now());
            let res = update::check();
            match &res {
                Ok(Some(r)) => {
                    let mut p = prefs.lock().unwrap();
                    p.update_cache = update::to_manifest(r);
                    save_prefs(&p);
                }
                Ok(None) => {
                    // já está atualizado: esquece a versão guardada e some com o aviso que veio dela
                    {
                        let mut p = prefs.lock().unwrap();
                        if !p.update_cache.is_empty() {
                            p.update_cache.clear();
                            save_prefs(&p);
                        }
                    }
                    let _ = w.upgrade_in_event_loop(|w| {
                        let u = w.global::<Update>();
                        if u.get_state() == 1 {
                            u.set_state(0);
                            u.set_popup(false);
                        }
                    });
                }
                Err(_) => {}
            }
            if let Ok(Some(r)) = res {
                *rel.lock().unwrap() = Some(r.clone());
                let (tx, rx) = mpsc::channel();
                let _ = w.upgrade_in_event_loop(move |w| {
                    let _ = tx.send((w.global::<Update>().get_state(), w.get_in_voice()));
                });
                let (state, in_voice) = rx.recv_timeout(Duration::from_secs(3)).unwrap_or((0, false));
                if state == 0 || state == 1 {
                    let auto = prefs.lock().unwrap().auto_update;
                    if first && auto && !cfg!(debug_assertions) {
                        // acabou de abrir o app com "Atualizar automaticamente": baixa e reabre sozinho
                        do_update(w.clone(), r, true);
                    } else {
                        // app já aberto: pop-up (1x por versão, fora de call) e faixa; nunca troca sozinho
                        let show_popup = !in_voice && popped.as_deref() != Some(r.version.as_str());
                        if show_popup {
                            popped = Some(r.version.clone());
                        }
                        let (w2, shown) = (w.clone(), r.clone());
                        let _ = w2.upgrade_in_event_loop(move |w| {
                            let u = w.global::<Update>();
                            if u.get_state() == 0 || u.get_state() == 1 {
                                show_release(&u, &shown);
                                u.set_state(1);
                                if show_popup {
                                    u.set_popup(true);
                                }
                            }
                        });
                    }
                }
            }
            first = false;
            // espera 5 min ou a janela voltar ao foco (se a última conferência foi há mais de 1 min)
            loop {
                let since = last_check.map_or(Duration::from_secs(300), |t| t.elapsed());
                let left = Duration::from_secs(300).saturating_sub(since);
                match wake_rx.recv_timeout(left) {
                    Ok(()) if since < Duration::from_secs(60) => continue,
                    _ => break,
                }
            }
        }
    });
}

impl Ctx {
    /// Sai da conta (já na thread da UI): encerra voz/gateway e volta ao login.
    /// "Sair" (botão da pessoa): além de limpar este PC, encerra a sessão no servidor, sem travar a
    /// tela se ele não responder. `logout` sozinho é para quando o servidor já encerrou a sessão.
    fn sign_out(&self) {
        if let Some(api) = self.api() {
            let in_voice = self.st.lock().unwrap().voice_channel != 0 || self.ui.upgrade().is_some_and(|w| w.get_in_voice());
            thread::spawn(move || {
                // primeiro tira da call (com a sessão ainda válida), depois encerra a sessão
                if in_voice {
                    let _ = api.set_voice_state(None, None);
                }
                let _ = api.logout();
            });
        }
        self.logout();
    }

    fn logout(&self) {
        remote::reset(self);
        // sai da call antes de apagar a sessão: o servidor ainda aceita o aviso de saída
        self.abandon_voice();
        self.generation.fetch_add(1, Ordering::SeqCst);
        clear_session();
        *self.st.lock().unwrap() = State::default();
        if let Some(w) = self.ui.upgrade() {
            w.set_logged_in(false);
            w.global::<Share>().invoke_set_fullscreen(false);
            security::reset_ui(&w);
            w.global::<Settings>().set_has_wallpaper(false);
            w.global::<Settings>().set_account_window(0);
            w.global::<Theme>().set_wallpaper_on(false);
            w.global::<Admin>().set_log_open(false);
            w.global::<Admin>().set_log_category(0);
            admin_ui::LOG_CATEGORY.store(0, Ordering::SeqCst);
            w.global::<Files>().set_view_open(false);
            w.global::<Gallery>().set_items(model(Vec::new()));
            attach::clear_pending(self);
            w.set_status("".into());

            w.set_modal(0);
            // nada fica "ocupado" para o próximo login, mesmo se algo ainda estava salvando
            w.set_srv_busy(false);
            w.global::<Admin>().set_busy(false);
            w.global::<Improve>().set_busy(false);
            let s = w.global::<Settings>();
            s.set_busy(false);
            s.set_open(false);

            s.set_msg("".into());
            s.set_page(0);
            s.set_vip_themes(false);
            s.set_vip_colors(false);
            s.set_vip_corners(false);
            s.set_vip_font(false);
            s.set_vip_frame(false);
            s.set_vip_sounds(false);
            s.set_vip_layout(false);
            s.set_vip_known(false);
            guildimg::forget();
            w.set_has_guild_icon(false);
            w.set_has_guild_banner(false);
            style::set_sound_vip(self, &w, false);
            apply_look(&w, &Look::default());
        }
    }

    /// Resultado de uma ação do modal de configurações do servidor.
    fn server_msg(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            push_toast(&w, ok, msg.clone());
            w.set_srv_busy(false);
            w.set_srv_msg_ok(ok);

            w.set_srv_msg(if ok { "".into() } else { msg.into() });
            // salvou: a janela fecha junto com o aviso de sucesso; se deu erro, continua aberta
            if ok {
                w.set_modal(0);
            }
        });
    }

    /// Resultado de uma ação da página de configurações: mostra na linha de status.
    fn settings_result(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let s = w.global::<Settings>();
            s.set_busy(false);
            s.set_msg_ok(ok);
            s.set_msg(if ok { "".into() } else { msg.clone().into() });
            if ok {
                s.set_account_window(0);
            }
            push_toast(&w, ok, msg);
        });
    }

    /// Roda `f` numa thread com a Api, marcando a página como ocupada.
    fn settings_task(&self, f: impl FnOnce(&Ctx, Api) + Send + 'static) {
        let Some(api) = self.api() else { return };
        // chamado pela interface: Enter repetido ou clique duplo não reenvia
        let Some(w) = self.ui.upgrade() else { return };
        let s = w.global::<Settings>();
        if s.get_busy() {
            return;
        }
        s.set_busy(true);
        s.set_msg("".into());
        let c = self.clone();
        thread::spawn(move || f(&c, api));
    }
}

fn wire_settings(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Settings>();
    {
        let c = ctx.clone();
        s.on_logout(move || c.sign_out());
        let c = ctx.clone();
        s.on_ptt_changed(move |p| c.set_ptt_pref(p));
        let c = ctx.clone();
        let ui = window.as_weak();
        s.on_overlay_changed(move || {
            let Some(w) = ui.upgrade() else { return };
            let s = w.global::<Settings>();
            {
                let mut p = c.prefs.lock().unwrap();
                p.overlay = s.get_overlay_on();
                p.overlay_corner = s.get_overlay_corner().clamp(0, 3) as u8;
                p.overlay_opacity = s.get_overlay_opacity().clamp(0, 100) as u8;
                save_prefs(&p);
            }
            c.push_channels();
        });
    }
    {
        let c = ctx.clone();
        s.on_capture_ptt_key(move || {
            let c = c.clone();
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Settings>().set_capturing(true));
            thread::spawn(move || {
                // Esc ou 8 s sem tecla = cancela e mantém a atual.
                if let Some(vk) = keys::wait_for_chord(Duration::from_secs(8)) {
                    {
                        let mut p = c.prefs.lock().unwrap();
                        p.ptt_vk = vk;
                        save_prefs(&p);
                    }
                    c.voice_send(VoiceCmd::SetPttKey(vk));
                }
                let name = keys::chord_name(c.prefs.lock().unwrap().ptt_vk);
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
        s.on_save_profile(move |name, bio_changed, bio| {
            let name = name.trim().to_string();
            let bio = bio.trim().to_string();
            if bio_changed && bio.chars().count() > 190 {
                c.settings_result(false, "A descrição pode ter no máximo 190 caracteres.");
                return;
            }
            c.settings_task(move |c, api| {
                if !name.is_empty() {
                    match api.update_display_name(&name) {
                        Ok(u) => {
                            if let Some(me) = c.st.lock().unwrap().user.as_mut() {
                                *me = u;
                            }
                            c.push_sidebar();
                        }
                        Err(e) => return c.settings_result(false, e),
                    }
                }
                if bio_changed {
                    if let Err(e) = api.set_bio(&bio) {
                        return c.settings_result(false, e);
                    }
                    let saved = bio.clone();
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Settings>().set_bio(saved.into()));
                }
                c.settings_result(true, "Perfil salvo.");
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
                Ok(()) => {
                    let _ = c.ui.upgrade_in_event_loop(|w| {
                        let s = w.global::<Security>();
                        s.set_password_changed(s.get_password_changed() + 1);
                    });
                    c.settings_result(true, "Senha alterada.");
                }
                Err(e) => c.settings_result(false, e),
            });
        });
    }
}

/// Menu de contexto de usuário: consulta contas e cargos e liga só o que a pessoa pode fazer.
fn wire_menus(window: &MainWindow, ctx: &Ctx) {
    {
        let c = ctx.clone();
        window.global::<Menus>().on_voice_disconnect(move |username| {
            let username = username.to_string();
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.voice_move(&username, None) {
                    Ok(()) => c.toast(true, "Pessoa desconectada da call."),
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        window.global::<Menus>().on_voice_mute(move |username, on, deaf| {
            let username = username.to_string();
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                let (mic, dv) = if deaf { (None, Some(on)) } else { (Some(on), None) };
                if let Err(e) = api.voice_mute(&username, mic, dv) {
                    c.toast(false, e);
                }
            });
        });
        // silenciar alguém só para mim: guarda no PC e aplica na hora
        let c = ctx.clone();
        window.global::<Menus>().on_local_mute_toggle(move |username| {
            let Some(id) = c.st.lock().unwrap().members.iter().find(|m| m.user.username == username.as_str()).map(|m| m.user.id.to_string()) else {
                return;
            };
            let pct = {
                let mut p = c.prefs.lock().unwrap();
                p.muted_marks.remove(&id);
                let pct = if p.muted_peers.remove(&id) {
                    p.volumes.get(&id).copied().unwrap_or(100)
                } else {
                    p.muted_peers.insert(id.clone());
                    0
                };
                save_prefs(&p);
                pct
            };
            c.voice_send(VoiceCmd::SetVolume { peer: id, pct });
            // anota no mudo novo em que estadia na call ele foi ligado
            let c = c.clone();
            thread::spawn(move || c.sync_voice());
        });
    }
    let open = std::rc::Rc::new(move |c: Ctx, username: String, x: f32, y: f32, admin: bool| {
        thread::spawn(move || {
            let Some(api) = c.api() else { return };
            let (me, perms, member, in_voice) = {
                let s = c.st.lock().unwrap();
                let member = s.members.iter().find(|m| m.user.username == username).cloned();
                let in_voice = s.voice_states.iter().any(|v| v.user.username == username);
                (s.user.clone(), s.perms.clone(), member, in_voice)
            };
            let Some(me) = me else { return };
            let has = |k: &str| perms.contains(k);
            // Contas e cargos só para quem administra; quem não administra vê só o Perfil.
            let admin_view = admin && (has("admin_panel") || has("edit_users") || has("disable_users") || has("delete_users") || has("manage_roles"));
            let found = if admin_view {
                match (api.list_users(), api.list_roles()) {
                    (Ok(u), Ok(r)) => u.into_iter().find(|u| u.user.username == username).map(|t| (t, r)),
                    _ => None,
                }
            } else {
                None
            };
            let (user, online) = match (&found, &member) {
                (Some((t, _)), m) => (t.user.clone(), m.as_ref().map(|m| m.online).unwrap_or(false)),
                (None, Some(m)) => (m.user.clone(), m.online),
                _ => return,
            };
            let is_self = user.id == me.id;
            let manageable = i_manage(&me, user.id, user.role);
            let (can_edit, can_disable, can_delete, can_roles) = if found.is_some() {
                (
                    has("edit_users") && (is_self || manageable),
                    has("disable_users") && !is_self && manageable,
                    has("delete_users") && !is_self && manageable,
                    // nos próprios cargos só o Dono supremo mexe
                    has("manage_roles") && manageable && (!is_self || me.id == supreme_id()),
                )
            } else {
                (false, false, false, false)
            };
            let can_dm = c.can_dm(user.id);
            let dm_blocked = c.st.lock().unwrap().dm.blocked.contains(&user.id);
            let me_in_voice = c.st.lock().unwrap().voice_states.iter().any(|v| v.user.id == me.id);
            // redefinir senha e 2FA de outra pessoa: só o dono, pela aba Membros
            let can_reset = found.is_some() && me.role == Role::Owner && !is_self && user.id != supreme_id() && manageable;
            let can_volume = me_in_voice && in_voice && !is_self;
            // acesso remoto: só para quem está na mesma call que este aparelho
            let same_call = !is_self && {
                let s = c.st.lock().unwrap();
                s.voice_channel != 0 && s.voice_states.iter().any(|v| v.user.id == user.id && v.channel_id == s.voice_channel)
            };
            let volume = c.prefs.lock().unwrap().volumes.get(&user.id.to_string()).copied().unwrap_or(100) as i32;
            let local_muted = c.prefs.lock().unwrap().muted_peers.contains(&user.id.to_string());
            // "Mutar/Desmutar (todos)" olha o mute imposto por moderador (que o servidor guarda), não o que a pessoa fez sozinha
            let guild = c.st.lock().unwrap().cur_guild;
            let (t_muted, t_deaf) = api
                .voice_states(guild)
                .ok()
                .and_then(|v| v.into_iter().find(|x| x.user.id == user.id))
                .map(|x| (x.forced_mic, x.forced_deaf))
                .unwrap_or((false, false));
            // mutar e mover: só quem está abaixo no cargo (mesma regra do servidor)
            let can_mute = has("mute_members") && in_voice && me_in_voice && !is_self && manageable;
            let can_voice = has("move_members") && in_voice && (is_self || manageable);
            // Só oferece cargos cujas permissões a pessoa também tem (ninguém dá o que não tem).
            let (opts, email, disabled): (Vec<RoleOpt>, String, bool) = match &found {
                Some((t, roles)) => (
                    roles
                        .iter()
                        .filter(|r| me.role == Role::Owner || r.perms.iter().all(|p| perms.contains(p)))
                        .map(|r| RoleOpt {
                            id: r.id.to_string().into(),
                            name: r.name.clone().into(),
                            color: parse_hex(&r.color).unwrap_or_else(|| rgb(0x5865f2)),
                            has: has_role(&t.user, &t.roles, r),
                        })
                        .collect(),
                    t.email.clone().unwrap_or_default(),
                    t.disabled,
                ),
                None => (Vec::new(), String::new(), false),
            };
            let _ = c.ui.upgrade_in_event_loop(move |w| {
                let m = w.global::<Menus>();
                m.set_target(user.username.clone().into());
                m.set_target_name(style::nick(&user.username, &user.display_name).into());
                m.set_target_initials(initials(&user.display_name).into());
                m.set_target_tint(tint_of(user.id));
                m.set_target_color(role_color_for(user.id, user.role));
                let (ph, has_ph) = extras::photo_of(user.id);
                m.set_target_photo(ph);
                m.set_target_has_photo(has_ph);
                m.set_target_role(role_label(user.role).into());
                m.set_target_online(online);
                m.set_target_email(email.into());
                m.set_target_disabled(disabled);
                m.set_can_dm(can_dm);
                w.global::<Dm>().set_menu_blocked(dm_blocked);
                m.set_can_edit(can_edit);
                m.set_can_disable(can_disable);
                m.set_can_delete(can_delete);
                m.set_can_reset(can_reset);
                m.set_can_roles(can_roles);
                m.set_can_voice(can_voice);
                m.set_can_volume(can_volume);
                m.set_can_remote(same_call && w.global::<crate::Remote>().get_allowed());
                m.set_local_muted(local_muted);
                m.set_can_mute(can_mute);
                m.set_target_muted(t_muted);
                m.set_target_deaf(t_deaf);
                m.set_volume(volume);
                m.set_roles(model(opts));
                m.set_x(x);
                m.set_y(y);
                m.set_kind(3);
            });
        });
    });
    let o1 = open.clone();
    let c1 = ctx.clone();
    window.global::<Menus>().on_open_user(move |u, x, y| o1(c1.clone(), u.to_string(), x, y, false));
    let c2 = ctx.clone();
    window.global::<Menus>().on_open_user_admin(move |u, x, y| open(c2.clone(), u.to_string(), x, y, true));
}

static NEXT_TOAST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(1);

/// Mostra um aviso no canto inferior direito (some sozinho em alguns segundos). Só na thread da UI.
fn push_toast(w: &MainWindow, ok: bool, msg: String) {
    if msg.trim().is_empty() {
        return;
    }
    let model = w.global::<Toasts>().get_items();
    let Some(vm) = model.as_any().downcast_ref::<VecModel<ToastItem>>() else { return };
    let id = NEXT_TOAST.fetch_add(1, Ordering::Relaxed);
    vm.push(ToastItem { id, text: msg.into(), ok });
    while vm.row_count() > 4 {
        vm.remove(0);
    }
    let weak = w.as_weak();
    slint::Timer::single_shot(Duration::from_secs(if ok { 5 } else { 8 }), move || remove_toast(&weak, id));
}

fn remove_toast(w: &Weak<MainWindow>, id: i32) {
    let Some(w) = w.upgrade() else { return };
    let model = w.global::<Toasts>().get_items();
    let Some(vm) = model.as_any().downcast_ref::<VecModel<ToastItem>>() else { return };
    if let Some(i) = (0..vm.row_count()).find(|&i| vm.row_data(i).map(|t| t.id) == Some(id)) {
        vm.remove(i);
    }
}

/// Aparência: salva por usuário e aplica na hora.
/// Dono supremo troca o ícone/posição da coroa: aparece na hora para ele e o servidor avisa os outros.
fn wire_crown(window: &MainWindow, ctx: &Ctx) {
    let c = ctx.clone();
    window.global::<Crown>().on_save(move |icon, pos| {
        let (icon, pos) = (icon.to_string(), pos.to_string());
        {
            let (i, p) = (icon.clone(), pos.clone());
            let _ = c.ui.upgrade_in_event_loop(move |w| {
                let k = w.global::<Crown>();
                k.set_icon(i.into());
                k.set_pos(p.into());
            });
        }
        let Some(api) = c.api() else { return };
        let c = c.clone();
        thread::spawn(move || {
            if let Err(e) = api.set_crown(&icon, &pos) {
                c.admin_msg(false, e);
                // volta para o que o servidor tem
                c.load_base_roles(&api);
            }
        });
    });
}

fn wire_look(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Settings>();
    {
        let c = ctx.clone();
        s.on_appearance_changed(move || {
            let Some(w) = c.ui.upgrade() else { return };
            let look = collect_look(&w);
            style::save(&c, &look);
            w.global::<Theme>().set_system_dark(system_is_dark());
            w.global::<Settings>().set_accent_hex(look.accent.clone().into());
            apply_scale(&w, look.scale);
        });
        let c = ctx.clone();
        s.on_set_accent_hex(move |hex| {
            let Some(w) = c.ui.upgrade() else { return };
            // sem "cores", só valem a cor padrão e, com "temas", as cores dos temas VIP
            let st = w.global::<Settings>();
            let allowed = st.get_vip_colors() || hex == "#f5b324" || (st.get_vip_themes() && ["#6366f1", "#10b981", "#ec4899"].contains(&hex.as_str()));
            if !allowed {
                return;
            }
            match parse_hex(&hex) {
                Some(col) => {
                    w.global::<Theme>().set_accent_base(col);
                    w.global::<Settings>().set_msg("".into());
                    let look = collect_look(&w);
                    style::save(&c, &look);
                    w.global::<Settings>().set_accent_hex(look.accent.into());
                }
                None => {
                    let st = w.global::<Settings>();
                    st.set_msg_ok(false);
                    st.set_msg("Cor inválida: use o formato #rrggbb.".into());
                }
            }
        });
    }
}

fn wire_drag(window: &MainWindow, ctx: &Ctx) {
    let c = ctx.clone();
    window.global::<Drag>().on_drop(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let d = w.global::<Drag>();
        let (kind, id, hk, hid, after) = (d.get_kind(), d.get_id().to_string(), d.get_hover_kind(), d.get_hover_id().to_string(), d.get_hover_after());
        // arrastar cargo usa a posição calculada na tela (as linhas abrem espaço), não o alvo sob o ponteiro
        let slot = d.get_kind().eq(&4).then(|| w.global::<Admin>().get_drag_slot());
        if kind != 4 && (hk == 0 || id == hid) {
            return;
        }
        let c = c.clone();
        thread::spawn(move || {
            let Some(api) = c.api() else { return };
            let (cats, chans) = {
                let s = c.st.lock().unwrap();
                (s.categories.clone(), s.channels.clone())
            };
            let guild = c.st.lock().unwrap().cur_guild;
            let hid_n = hid.parse::<Id>().unwrap_or(0);
            let res: Result<(), String> = match (kind, hk) {
                // pessoa -> canal de voz
                (1, 1) => match chans.iter().find(|ch| ch.id == hid_n && ch.kind == ChannelKind::Voice) {
                    Some(_) => api.voice_move(&id, Some(hid_n)).map(|_| {
                        c.toast(true, "Pessoa movida para outra call.");
                    }),
                    None => return,
                },
                // canal -> canal (mesma categoria do alvo, antes/depois dele) ou -> categoria (no topo)
                (2, 1) | (2, 2) => {
                    let Ok(src) = id.parse::<Id>() else { return };
                    let (cat, pos) = if hk == 1 {
                        let Some(t) = chans.iter().find(|ch| ch.id == hid_n) else { return };
                        let cat = t.category_id;
                        let sibs: Vec<Id> = chans.iter().filter(|ch| ch.category_id == cat && ch.id != src).map(|ch| ch.id).collect();
                        let idx = sibs.iter().position(|i| *i == hid_n).unwrap_or(0);
                        (cat, idx + usize::from(after))
                    } else {
                        ((hid_n != 0).then_some(hid_n), 0)
                    };
                    api.move_channel(src, cat, pos as i32)
                }
                // categoria -> categoria/canal (posição entre as categorias)
                (3, 1) | (3, 2) => {
                    let Ok(src) = id.parse::<Id>() else { return };
                    let target_cat = if hk == 2 {
                        hid_n
                    } else {
                        match chans.iter().find(|ch| ch.id == hid_n).and_then(|ch| ch.category_id) {
                            Some(c) => c,
                            None => return,
                        }
                    };
                    if target_cat == 0 || target_cat == src {
                        return;
                    }
                    let sibs: Vec<Id> = cats.iter().filter(|x| x.id != src).map(|x| x.id).collect();
                    let idx = sibs.iter().position(|i| *i == target_cat).unwrap_or(0);
                    api.move_category(src, (idx + usize::from(after)) as i32)
                }
                // cargo -> posição onde as linhas abriram espaço: a nova ordem vira a hierarquia
                (4, _) => {
                    let Ok(src) = id.parse::<Id>() else { return };
                    let before: Vec<Id> = c.st.lock().unwrap().roles.iter().map(|r| r.id).collect();
                    let mut order: Vec<Id> = before.iter().copied().filter(|i| *i != src).collect();
                    let at = (slot.unwrap_or(0).max(0) as usize).min(order.len());
                    order.insert(at, src);
                    // sem mudança = nada a salvar (qualquer cargo pode ir para qualquer lugar; o servidor confere)
                    if order == before {
                        return;
                    }
                    api.reorder_roles(order).map(|list| {
                        c.st.lock().unwrap().roles = list;
                        c.load_base_roles(&api);
                        c.admin_load(&api, 3);
                        c.toast(true, "Ordem dos cargos salva.");
                    })
                }
                _ => return,
            };
            match res {
                Ok(()) => {
                    if kind == 2 || kind == 3 {
                        c.reload_layout(guild);
                    }
                }
                Err(e) => c.toast(false, e),
            }
        });
    });
}

/// Escolha de microfone e fone (Configurações > Voz e vídeo).
fn wire_devices(window: &MainWindow, ctx: &Ctx) {
    let st = window.global::<Settings>();
    {
        let c = ctx.clone();
        st.on_refresh_devices(move || {
            let c = c.clone();
            thread::spawn(move || {
                let (mics, speakers) = novinho_client_voice::list_devices();
                let cameras = novinho_client_voice::camera::list();
                let (mic, speaker, camera) = {
                    let p = c.prefs.lock().unwrap();
                    (p.mic.clone(), p.speaker.clone(), p.camera.clone())
                };
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let s = w.global::<Settings>();
                    s.set_cameras(model(cameras.into_iter().map(SharedString::from).collect()));
                    s.set_camera(camera.into());
                    s.set_mics(model(mics.into_iter().map(SharedString::from).collect()));
                    s.set_speakers(model(speakers.into_iter().map(SharedString::from).collect()));
                    s.set_mic(mic.into());
                    s.set_speaker(speaker.into());
                });
            });
        });
    }
    {
        let c = ctx.clone();
        st.on_pick_device(move |kind, name| {
            let name = name.to_string();
            if kind == 3 {
                let mut p = c.prefs.lock().unwrap();
                p.camera = name.clone();
                save_prefs(&p);
                drop(p);
                if let Some(w) = c.ui.upgrade() {
                    w.global::<Settings>().set_camera(name.into());
                }
                c.toast(true, "Câmera alterada. Vale na próxima vez que ligar o vídeo.");
                return;
            }
            let (mic, speaker) = {
                let mut p = c.prefs.lock().unwrap();
                if kind == 1 {
                    p.mic = name.clone();
                } else {
                    p.speaker = name.clone();
                }
                save_prefs(&p);
                (p.mic.clone(), p.speaker.clone())
            };
            if let Some(w) = c.ui.upgrade() {
                let s = w.global::<Settings>();
                s.set_mic(mic.clone().into());
                s.set_speaker(speaker.clone().into());
            }
            c.voice_send(VoiceCmd::SetDevices { mic, speaker });
            c.toast(true, if kind == 1 { "Microfone alterado." } else { "Saída de áudio alterada." });
        });
    }
}

/// Compartilhar tela: lista de fontes, iniciar/parar a transmissão e assistir.
fn wire_share(window: &MainWindow, ctx: &Ctx) {
    use novinho_client_voice::screen::{list_sources, Res, ShareQuality};
    let sh = window.global::<Share>();
    {
        let c = ctx.clone();
        sh.on_refresh(move || {
            let c = c.clone();
            thread::spawn(move || {
                let (wins, screens) = list_sources();
                let item = |s: novinho_client_voice::screen::SourceInfo| ShareSource {
                    id: s.id.to_string().into(),
                    title: s.title.into(),
                };
                let wins: Vec<ShareSource> = wins.into_iter().map(item).collect();
                let screens: Vec<ShareSource> = screens.into_iter().map(item).collect();
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let s = w.global::<Share>();
                    // Abre sempre com algo escolhido: a primeira janela (ou a primeira tela, sem janelas).
                    let (tab, sel) = match (wins.first(), screens.first()) {
                        (Some(f), _) => (0, f.id.clone()),
                        (None, Some(f)) => (1, f.id.clone()),
                        (None, None) => (0, SharedString::new()),
                    };
                    s.set_windows(model(wins));
                    s.set_screens(model(screens));
                    s.set_tab(tab);
                    s.set_selected(sel);
                });
            });
        });
    }
    {
        let c = ctx.clone();
        let w = window.as_weak();
        sh.on_start(move || {
            let Some(w) = w.upgrade() else { return };
            let s = w.global::<Share>();
            let Ok(source_id) = s.get_selected().parse::<u64>() else { return };
            let quality = ShareQuality {
                res: if s.get_res() == 1 { Res::P1080 } else { Res::P720 },
                fps: [15, 30, 60][s.get_fps().clamp(0, 2) as usize],
            };
            let selected = s.get_selected();
            let list = if s.get_tab() == 1 { s.get_screens() } else { s.get_windows() };
            if let Some(source) = slint::Model::iter(&list).find(|x| x.id == selected) {
                s.set_current_title(source.title);
            }
            s.set_current(selected);
            c.voice_send(VoiceCmd::StartShare { source_id, monitor: s.get_tab() == 1, quality, cursor: s.get_cursor(), sound: s.get_sound() });
        });
    }
    {
        let c = ctx.clone();
        sh.on_stop(move || c.voice_send(VoiceCmd::StopShare));
    }
    {
        let c = ctx.clone();
        let w = window.as_weak();
        sh.on_watch(move |name| {
            // a minha própria transmissão: abre igual à de outra pessoa (só quando eu clico)
            if c.st.lock().unwrap().user.as_ref().is_some_and(|u| u.display_name == name.as_str()) {
                if let Some(w) = w.upgrade() {
                    let s = w.global::<Share>();
                    s.set_watching(name);
                    s.set_has_frame(false);
                }
                novinho_client_voice::viewer::set_self_view(true);
                return;
            }
            let Some(id) = c.st.lock().unwrap().peer_ids.get(name.as_str()).cloned() else { return };
            if let Some(w) = w.upgrade() {
                let s = w.global::<Share>();
                s.set_watching(name);
                s.set_has_frame(false);
                // cada transmissão começa no volume normal
                s.set_stream_volume(100);
                s.set_stream_muted(false);
            }
            c.voice_send(VoiceCmd::SetShareVolume { peer: id.clone(), pct: 100 });
            c.voice_send(VoiceCmd::Watch(id));
        });
    }
    {
        let c = ctx.clone();
        let w = window.as_weak();
        sh.on_stream_volume_changed(move || {
            let Some(w) = w.upgrade() else { return };
            let s = w.global::<Share>();
            let name = s.get_watching();
            let Some(id) = c.st.lock().unwrap().peer_ids.get(name.as_str()).cloned() else { return };
            let pct = if s.get_stream_muted() { 0 } else { s.get_stream_volume().clamp(0, 300) as u32 };
            c.voice_send(VoiceCmd::SetShareVolume { peer: id, pct });
        });
    }
    {
        let c = ctx.clone();
        let w = window.as_weak();
        sh.on_unwatch(move || {
            novinho_client_voice::viewer::set_self_view(false);
            c.voice_send(VoiceCmd::Unwatch);
            if let Some(w) = w.upgrade() {
                let s = w.global::<Share>();
                s.set_watching(SharedString::new());
                s.set_has_frame(false);
            }
        });
    }
}

/// Volume pessoal de cada pessoa (clique direito > Volume do usuário): guarda no PC e aplica na hora.
fn wire_volume(window: &MainWindow, ctx: &Ctx) {
    let c = ctx.clone();
    window.global::<Menus>().on_volume_changed(move |username, pct| {
        let pct = pct.clamp(0, 300) as u32;
        let Some(id) = c
            .st
            .lock()
            .unwrap()
            .members
            .iter()
            .find(|m| m.user.username == username.as_str())
            .map(|m| m.user.id.to_string())
        else {
            return;
        };
        {
            let mut p = c.prefs.lock().unwrap();
            if pct == 100 {
                p.volumes.remove(&id);
            } else {
                p.volumes.insert(id.clone(), pct);
            }
            save_prefs(&p);
        }
        // silenciado só para mim: o volume guardado vale quando reativar o som
        if !c.prefs.lock().unwrap().muted_peers.contains(&id) {
            c.voice_send(VoiceCmd::SetVolume { peer: id, pct });
        }
    });
}

/// Tela da call: clique direito numa pessoa abre o mesmo menu de usuário da lista de canais.
fn wire_call(window: &MainWindow) {
    let w = window.as_weak();
    window.global::<Call>().on_menu(move |username, x, y| {
        if let Some(w) = w.upgrade() {
            w.global::<Menus>().invoke_open_user(username, x, y);
        }
    });
}

/// (microfone, fone) mudos de quem está na call pelo site, segundo o servidor. Quem entra já mudo ou tem o
/// microfone cortado pelo iPhone não aparece mudo na sala de voz. App de PC (`platform` vazio) nunca conta
/// aqui: o aviso dele pode chegar atrasado e mostrar mudo quem está falando.
fn site_mute(s: &VoiceStatus) -> (bool, bool) {
    let site = !s.platform.is_empty();
    (site && (s.self_mute || s.self_deaf), site && s.self_deaf)
}

/// Ícone de onde a pessoa está na call (igual ao site): app de PC não mostra nada,
/// site no celular = celular (48), site no computador ou navegador não identificado = computador (37).
fn plat_icon(p: &str) -> i32 {
    match p {
        "mobile" => 48,
        "pc" | "web" => 37,
        _ => 0,
    }
}
