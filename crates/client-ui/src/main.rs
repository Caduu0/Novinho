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
    save_session, spawn_gateway,
    view::{avatar_color, describe_log, full_detail, group_members, initials},

    Api, GatewayMsg, SavedSession,
};
use novinho_client_voice::{keys, sound::Sound, Cue, VoiceCmd, VoiceEvent, VoiceHandle};
use novinho_proto::{
    AdminUser, AuditEntry, Category, Channel, ChannelKind, Event, Guild, Id, MemberInfo, Message, Perm, Role, RoleDef,
    User, VoiceState,
};
use slint::{ComponentHandle, Model, ModelRc, SharedString, VecModel, Weak};

mod desktop;
mod extras;
mod improve;

mod ipc;
mod overlay;
mod win;

slint::include_modules!();

/// Mute imposto por um moderador (mic, fone): enquanto durar, a pessoa não consegue desmutar.
static FORCED_MIC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static FORCED_DEAF: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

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
    w.global::<Theme>().set_ui_scale(pct.clamp(75, 200) as f32 / 100.0);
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
}

fn collect_look(w: &MainWindow) -> Look {
    let t = w.global::<Theme>();
    let s = w.global::<Settings>();
    Look {
        theme: t.get_mode(),
        density: t.get_density(),
        font: t.get_font_scale(),
        scale: s.get_ui_scale(),
        accent: color_hex(t.get_accent_base()),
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

fn base_role_of(id: Id) -> Option<Role> {
    match id {
        1 => Some(Role::Owner),
        2 => Some(Role::Admin),
        3 => Some(Role::Member),
        _ => None,
    }
}

fn role_member_rows(users: &[AdminUser], rid: Id, q: &str, members: bool) -> Vec<RoleMember> {
    let base = base_role_of(rid);
    let q = q.to_lowercase();
    users
        .iter()
        .filter(|u| {
            let has = match base {
                Some(r) => u.user.role == r,
                None => u.roles.contains(&rid),
            };
            has == members
                && (q.is_empty() || u.user.display_name.to_lowercase().contains(&q) || u.user.username.to_lowercase().contains(&q))
        })
        .map(|u| RoleMember {
            username: u.user.username.clone().into(),
            name: u.user.display_name.clone().into(),
            initials: initials(&u.user.display_name).into(),
            tint: rgb(avatar_color(u.user.id)),
            name_color: role_color(u.user.role),
            photo: extras::photo_of(u.user.id).0,
            has_photo: extras::photo_of(u.user.id).1,
            removable: base != Some(Role::Member),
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
                            // Aplica o que o usuário já tinha marcado no rodapé.
                            me2.voice_send(VoiceCmd::SetMuted(w.get_muted()));
                            me2.voice_send(VoiceCmd::SetDeafened(w.get_deafened()));
                            me2.voice_send(VoiceCmd::SetPttKey(me2.prefs.lock().unwrap().ptt_vk));
                            me2.voice_send(VoiceCmd::SetMasterVolume(me2.prefs.lock().unwrap().speaker_volume));
                            me2.voice_send(VoiceCmd::SetPtt(w.get_ptt()));
                            // trocou de canal já mutado por moderador: o motor continua sabendo
                            me2.voice_send(VoiceCmd::SetForced { mic: FORCED_MIC.load(Ordering::SeqCst), deaf: FORCED_DEAF.load(Ordering::SeqCst) });
                            me2.sync_silenced();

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
                        FORCED_MIC.store(false, Ordering::SeqCst);
                        FORCED_DEAF.store(false, Ordering::SeqCst);
                        let _ = me.ui.upgrade_in_event_loop(|w| w.set_in_voice(false));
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
        let (vc, guild) = {
            let s = self.st.lock().unwrap();
            (s.voice_channel, s.cur_guild)
        };
        if vc != 0 {
            let _ = api.set_voice_state(Some(vc));
        }
        if guild == 0 {
            return;
        }
        if let Ok(vs) = api.voice_states(guild) {
            let changed = {
                let mut s = self.st.lock().unwrap();
                let key = |v: &[VoiceState]| {
                    let mut k: Vec<(Id, Id, bool, bool)> = v.iter().map(|x| (x.channel_id, x.user.id, x.forced_mic, x.forced_deaf)).collect();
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

    fn sync_silenced(&self) {
        let map = {
            let s = self.st.lock().unwrap();
            desktop::silenced_in(&s.voice_states, s.voice_channel)
        };
        self.voice_send(VoiceCmd::SetSilenced(map));
    }

    /// Um moderador mutou ou liberou meu microfone / fone.
    fn apply_forced(&self, mic: bool, deaf: bool) {
        let (was_mic, was_deaf) = (FORCED_MIC.swap(mic, Ordering::SeqCst), FORCED_DEAF.swap(deaf, Ordering::SeqCst));
        self.voice_send(VoiceCmd::SetForced { mic, deaf });
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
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
                        if let Some(e) = p.email {
                            w.set_email_text(e.into());
                            w.set_email_locked(true);
                        } else {
                            w.set_email_locked(false);
                        }
                        w.set_error("".into());
                    });
                }
                Err(_) => c.set_error("Convite inválido ou expirado."),
            }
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
        let (user, guilds, channels, cg, cc) = {
            let s = self.st.lock().unwrap();
            (s.user.clone(), s.guilds.clone(), s.channels.clone(), s.cur_guild, s.cur_channel)
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let gname = guilds.iter().find(|g| g.id == cg).map(|g| g.name.clone()).unwrap_or_default();
            let cname = channels.iter().find(|c| c.id == cc).map(|c| c.name.clone()).unwrap_or_default();
            if let Some(u) = &user {
                let s = w.global::<Settings>();
                s.set_username(u.username.clone().into());
                s.set_display_name(u.display_name.clone().into());
                s.set_initials(initials(&u.display_name).into());
                s.set_tint(rgb(avatar_color(u.id)));
                s.set_role_label(
                    role_label(u.role).into(),
                );
                w.set_username(u.display_name.clone().into());
                w.set_my_initials(initials(&u.display_name).into());
                w.set_my_tint(rgb(avatar_color(u.id)));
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
            w.set_guild_name(gname.into());
            w.set_channel_name(cname.into());
        });
    }

    /// Categorias, canais e quem está em cada canal de voz.
    fn push_channels(&self) {
        let (cats, chans, vs, speaking, live, collapsed, vch, muted, deaf, forced) = {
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
        let (ov_on, ov_corner, ov_opacity) = {
            let p = self.prefs.lock().unwrap();
            (p.overlay, p.overlay_corner, p.overlay_opacity)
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
                        username: v.user.username.clone().into(),
                        role: role_label(v.user.role).into(),
                        channel_id: v.channel_id.to_string().into(),
                        name: v.user.display_name.clone().into(),
                        initials: initials(&v.user.display_name).into(),
                        tint: rgb(avatar_color(v.user.id)),
                        name_color: role_color(v.user.role),
                        speaking: speaking.contains(&v.user.display_name),
                        live: live.contains(&v.user.display_name),
                        muted: muted.contains(&v.user.display_name),
                        deaf: deaf.contains(&v.user.display_name),
                        forced: forced.contains(&v.user.display_name),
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
                    tint: rgb(avatar_color(v.user.id)),
                    name_color: role_color(v.user.role),
                    speaking: speaking.contains(&v.user.display_name),
                    live: live.contains(&v.user.display_name),
                    muted: muted.contains(&v.user.display_name),
                    deaf: deaf.contains(&v.user.display_name),
                    forced: forced.contains(&v.user.display_name),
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
                let show = ov_on && !call_users.is_empty();
                o.set_users(model(call_users.clone()));
                overlay::apply(&o, show, ov_corner, ov_opacity);
            }
            w.global::<Call>().set_users(model(call_users));
        });
    }

    fn push_members(&self) {
        let members = self.st.lock().unwrap().members.clone();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let mut items = Vec::new();
            for g in group_members(members) {
                items.push(MemberItem {
                    role: SharedString::new(),
                    header: format!(
                        "{} — {}",
                        if g.title == novinho_client_core::view::OFFLINE_TITLE {
                            g.title.clone()
                        } else {
                            g.members.first().map(|m| role_label(m.user.role)).filter(|n| !["Dono", "Admin", "Membro"].contains(&n.as_str())).map(|n| n.to_uppercase()).unwrap_or(g.title.clone())
                        },
                        g.members.len()
                    )
                    .into(),
                    username: SharedString::new(),
                    name: SharedString::new(),
                    initials: SharedString::new(),
                    tint: rgb(0),
                    name_color: rgb(0xffffff),
                    online: false,
                    photo: Default::default(),
                    has_photo: false,
                });
                for m in g.members {
                    items.push(MemberItem {
                        role: role_label(m.user.role).into(),
                        header: SharedString::new(),
                        username: m.user.username.clone().into(),
                        name: m.user.display_name.clone().into(),
                        initials: initials(&m.user.display_name).into(),
                        tint: rgb(avatar_color(m.user.id)),
                        name_color: role_color(m.user.role),
                        online: m.online,
                        photo: extras::photo_of(m.user.id).0,
                        has_photo: extras::photo_of(m.user.id).1,
                    });
                }
            }
            w.set_members(model(items));
        });
    }

    fn push_messages(&self) {
        let (msgs, online, me_id, me_name, can_manage) = {
            let s = self.st.lock().unwrap();
            let online: HashSet<Id> = s.members.iter().filter(|m| m.online).map(|m| m.user.id).collect();
            let (id, name) = s.user.as_ref().map(|u| (u.id, u.username.clone())).unwrap_or_default();
            (s.messages.clone(), online, id, name, s.perms.contains("manage_messages"))
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            w.set_messages(model(
                msgs.iter()
                    .map(|m| MessageItem {
                        id: m.id.to_string().into(),
                        mention: m.author.id != me_id && extras::mentions(&m.content, &me_name),
                        can_delete: can_manage || m.author.id == me_id,
                        mine: m.author.id == me_id,
                        edited: m.edited,
                        photo: extras::photo_of(m.author.id).0,
                        has_photo: extras::photo_of(m.author.id).1,
                        username: m.author.username.clone().into(),
                        role: role_label(m.author.role).into(),
                        online: online.contains(&m.author.id),
                        author: m.author.display_name.clone().into(),
                        text: m.content.clone().into(),
                        time: hhmm(m.created_at).into(),
                        initials: initials(&m.author.display_name).into(),
                        tint: rgb(avatar_color(m.author.id)),
                        name_color: role_color(m.author.role),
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
                self.want_avatars();
                let my_id = self.st.lock().unwrap().user.as_ref().map(|u| u.id).unwrap_or(0);
                self.profile_changed(my_id);
                if let Some(c) = first_text {
                    self.load_channel(c);
                }
            }
            Err(e) => self.set_status(e),
        }
    }

    /// Recarrega só a estrutura (canais, categorias, quem está na call), sem trocar de canal.
    fn reload_layout(&self, guild: Id) {
        let Some(api) = self.api() else { return };
        let (Ok(ch), Ok(cats)) = (api.channels(guild), api.categories(guild)) else { return };
        let vs = api.voice_states(guild).unwrap_or_default();
        {
            let mut s = self.st.lock().unwrap();
            s.channels = ch;
            s.categories = cats;
            s.voice_states = vs;
        }
        self.push_channels();
        self.push_sidebar();
        self.sync_forced();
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
        let list = api.my_perms().unwrap_or_default();
        self.st.lock().unwrap().perms = list.iter().cloned().collect();
        self.push_messages();
        self.apply_wallpaper();
        let owner = self.st.lock().unwrap().user.as_ref().is_some_and(|u| u.role == Role::Owner);
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let has = |k: &str| list.iter().any(|p| p == k);
            let p = w.global::<Perms>();
            p.set_owner(owner);
            p.set_panel(has("admin_panel"));
            p.set_server(has("manage_server"));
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
        });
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
        self.push_members();
        self.push_channels();
    }

    fn close_modal(&self) {
        let _ = self.ui.upgrade_in_event_loop(|w| w.set_modal(0));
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
            ctx.load_my_bio();
            ctx.load_notify_prefs();
            ctx.refresh_perms();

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
                let vc = self.st.lock().unwrap().voice_channel;
                if vc != 0 {
                    if let Some(api) = self.api() {
                        let _ = api.set_voice_state(Some(vc));
                    }
                }
                self.refresh_perms();
                self.reload_all();
            }
            Event::MessageCreate(m) => {
                if !self.st.lock().unwrap().messages.iter().any(|x| x.id == m.id) {
                    self.notify_message(&m);
                }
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
            Event::MessageDelete { channel_id, message_id, .. } => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    let before = s.messages.len();
                    if channel_id == s.cur_channel {
                        s.messages.retain(|x| x.id != message_id);
                    }
                    s.messages.len() != before
                };
                if changed {
                    self.push_messages();
                }
            }
            Event::MessageUpdate(m) => {
                let changed = {
                    let mut s = self.st.lock().unwrap();
                    match s.messages.iter_mut().find(|x| x.id == m.id) {
                        Some(x) => {
                            x.content = m.content;
                            x.edited = true;
                            true
                        }
                        None => false,
                    }
                };
                if changed {
                    self.push_messages();
                }
            }
            Event::ProfileUpdate { user_id } => self.profile_changed(user_id),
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
                            *x = c;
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
                        c.st.lock().unwrap().user = Some(me);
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
                    c.logout();
                    if let Some(w) = c.ui.upgrade() {
                        w.set_error("Sua conta foi desativada. Fale com um administrador.".into());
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
                        // o mudo de moderador acompanha a pessoa quando ela muda de canal
                        let (forced_mic, forced_deaf) = s
                            .voice_states
                            .iter()
                            .find(|v| v.user.id == user.id)
                            .map(|v| (v.forced_mic, v.forced_deaf))
                            .unwrap_or_default();
                        s.voice_states.retain(|v| v.user.id != user.id);
                        if let Some(channel_id) = channel_id {
                            s.voice_states.push(VoiceState { channel_id, user, forced_mic, forced_deaf });
                        }

                        true
                    } else {
                        false
                    }
                };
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
    // Reiniciado por uma atualização: espera o processo antigo fechar (senão ele "ganha" a instância única).
    wait_for_old_instance();
    if let Ok(exe) = std::env::current_exe() {
        novinho_client_core::update::cleanup_old(&exe);
    }
    let Some(ipc_rx) = ipc::claim(&arg) else { return Ok(()) };
    ipc::register_protocol();

    // Renderer por software: desenha na CPU, sem disputar a GPU com o jogo.
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;

    let window = MainWindow::new()?;
    overlay::init();
    overlay::keep_on_top();
    window.set_app_version(format!("v{}", novinho_client_core::update::CURRENT_VERSION).into());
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
                    Ok(user) => {
                        c.enter(api, user);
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
                    Ok(auth) => {
                        if remember {
                            save_session(&SavedSession { server: api.base.clone(), token: auth.token });
                        } else {
                            clear_session();
                        }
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
                c.keep_pc_volume();

                let c = c.clone();
                thread::spawn(move || {
                    let Some(api) = c.api() else { return };
                    match api.voice_token(id) {
                        Ok(t) => {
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
        // Configurações do servidor (dono/admin): renomear, criar categoria e canal.
        let c = ctx.clone();
        window.on_rename_guild(move |name| {
            let name = name.trim().to_string();
            let guild = c.st.lock().unwrap().cur_guild;
            if name.is_empty() || guild == 0 {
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
            if name.is_empty() || guild == 0 {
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
        window.on_create_channel(move |name, voice, category| {
            let name = name.trim().to_string();
            let guild = c.st.lock().unwrap().cur_guild;
            if name.is_empty() || guild == 0 {
                return;
            }
            let category = category.parse::<Id>().ok();
            let kind = if voice { ChannelKind::Voice } else { ChannelKind::Text };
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
    wire_settings(&window, &ctx);
    wire_admin(&window, &ctx);
    extras::wire_profile(&window, &ctx);
    extras::init_sounds(&window, &ctx);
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
    extras::wire_compose(&window, &ctx);
    extras::wire_mic_test(&window, &ctx);
    extras::wire_hotkeys(&window, &ctx);
    improve::wire(&window, &ctx);
    extras::wire_access(&window, &ctx);
    desktop::wire(&window, &ctx);

    {
        let c = ctx.clone();
        window.on_edit_message(move |id, text| {
            let text = text.trim().to_string();
            let Ok(mid) = id.parse::<Id>() else { return };
            let channel = c.st.lock().unwrap().cur_channel;
            if text.is_empty() || channel == 0 {
                return;
            }
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.edit_message(channel, mid, &text) {
                    Ok(()) => {
                        // o servidor também avisa pelo gateway; aplicar já deixa a tela instantânea
                        if let Some(me) = c.st.lock().unwrap().user.clone() {
                            let m = Message { id: mid, channel_id: channel, guild_id: 0, author: me, content: text, created_at: 0, edited: true };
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
        window.on_leave_voice(move || c.voice_send(VoiceCmd::Leave));
    }
    wire_share(&window, &ctx);
    wire_volume(&window, &ctx);
    wire_call(&window);
    {
        let c = ctx.clone();
        window.global::<Call>().on_toggle_camera(move || {
            let on = c.ui.upgrade().map(|w| w.global::<Call>().get_camera_on()).unwrap_or(false);
            c.voice_send(if on { VoiceCmd::StopCamera } else { VoiceCmd::StartCamera(String::new()) });
        });
    }
    {
        let c = ctx.clone();
        window.on_logout(move || c.logout());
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
    // Sempre abre maximizado.
    // (a janela de verdade só existe quando o laço de eventos começa; por isso o adiamento)
    {
        let w = window.as_weak();
        slint::Timer::single_shot(Duration::from_millis(50), move || {
            if let Some(w) = w.upgrade() {
                w.window().set_maximized(true);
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
    window.run()
}

/// Se `NOVINHO_WAIT_PID` existe, espera esse processo terminar (no máximo 15 s).
fn wait_for_old_instance() {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
    };
    let Some(pid) = std::env::var("NOVINHO_WAIT_PID").ok().and_then(|v| v.parse::<u32>().ok()) else { return };
    std::env::remove_var("NOVINHO_WAIT_PID");
    unsafe {
        let h = OpenProcess(PROCESS_SYNCHRONIZE, 0, pid);
        if !h.is_null() {
            WaitForSingleObject(h, 15_000);
            CloseHandle(h);
        }
    }
}

/// Atualização automática: confere no começo e a cada 6 h; baixa sob demanda e reinicia com a troca.
/// Baixa a versão nova. Com `auto`, troca o exe e reabre o app sozinho assim que terminar.
fn do_update(w: Weak<MainWindow>, r: novinho_client_core::update::Release, auto: bool) {
    use novinho_client_core::update;
    let Ok(exe) = std::env::current_exe() else { return };
    let w0 = w.clone();
    let v = r.version.clone();
    let _ = w0.upgrade_in_event_loop(move |w| {
        let u = w.global::<Update>();
        u.set_version(v.into());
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
            u.set_version(r.version.clone().into());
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
    // Atualização obrigatória: ao abrir o app já confere e, havendo versão nova, baixa e reabre sozinho
    // (todo mundo sempre na última versão). Depois, confere a cada 30 min: fora de uma call atualiza
    // sozinho; dentro de uma call só avisa, para não derrubar a conversa. Em build de desenvolvimento
    // (debug) nunca troca o exe sozinho.
    let w = window.as_weak();
    thread::spawn(move || {
        let mut first = true;
        loop {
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
                    if auto && !cfg!(debug_assertions) && !(in_voice && !first) {
                        // configuração "Atualizar automaticamente": baixa e reabre sozinho
                        do_update(w.clone(), r, true);
                    } else {
                        // senão, avisa: pop-up grande ao abrir o app e faixa depois
                        let (w2, v, show_popup) = (w.clone(), r.version.clone(), first);
                        let _ = w2.upgrade_in_event_loop(move |w| {
                            let u = w.global::<Update>();
                            if u.get_state() == 0 {
                                u.set_version(v.into());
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
            thread::sleep(Duration::from_secs(30 * 60));
        }
    });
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
            w.global::<Share>().invoke_set_fullscreen(false);
            w.global::<Settings>().set_has_wallpaper(false);
            w.global::<Settings>().set_em(0);
            w.global::<Theme>().set_wallpaper_on(false);
            w.global::<Admin>().set_log_open(false);
            w.set_status("".into());

            w.set_modal(0);
            let s = w.global::<Settings>();
            s.set_open(false);
            s.set_msg("".into());
            s.set_page(0);
            apply_look(&w, &Look::default());
        }
    }

    /// Resultado de uma ação do modal de configurações do servidor.
    fn server_msg(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            push_toast(&w, ok, msg.clone());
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
                s.set_em(0);
            }
            push_toast(&w, ok, msg);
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
}

fn dmhm(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%d/%m %H:%M").to_string())
        .unwrap_or_default()
}

/// Data e hora completas (janela "Ver mais" dos logs).
fn full_date(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%d/%m/%Y às %H:%M:%S").to_string())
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

fn role_rows(roles: &[RoleDef], q: &str) -> Vec<RoleRow> {
    roles
        .iter()
        .filter(|r| q.is_empty() || r.name.to_lowercase().contains(q))
        .map(|r| RoleRow {
            base: r.base.clone().into(),
            id: r.id.to_string().into(),
            name: r.name.clone().into(),
            color: parse_hex(&r.color).unwrap_or_else(|| rgb(0x5865f2)),
            members: r.members.to_string().into(),
            perms: format!("{} permissões", r.perms.len()).into(),
        })
        .collect()
}

impl Ctx {
    fn admin_msg(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let a = w.global::<Admin>();
            push_toast(&w, ok, msg.clone());
            a.set_msg_ok(ok);
            a.set_msg(if ok { "".into() } else { msg.into() });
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

    /// O cargo atual libera a aba `tab` do painel?
    fn tab_allowed(&self, tab: i32) -> bool {
        let perms = &self.st.lock().unwrap().perms;
        perms.contains("admin_panel") && Perm::tab(tab.max(0) as usize).map(|p| perms.contains(p.as_str())).unwrap_or(false)
    }

    /// Carrega os dados de uma aba (chamar dentro de `admin_task`).
    fn admin_load(&self, api: &Api, tab: i32) {
        let r: Result<(), String> = (|| {
            match tab {
                0 => {
                    let o = api.overview()?;
                    let n_inv = o.invites;
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_n_users(o.users.to_string().into());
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
                    let my_perms = self.st.lock().unwrap().perms.clone();
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                    let has = |k: &str| my_perms.contains(k);
                    let rows: Vec<AdminMember> = users
                        .into_iter()
                        .map(|au| {
                            let email = au.email.unwrap_or_default();
                            let disabled = au.disabled;
                            let u = au.user;
                            let other = Some(u.id) != my_id && u.role != Role::Owner;
                            let manageable = me == Role::Owner || u.role == Role::Member;
                            AdminMember {
                                username: u.username.clone().into(),
                                initials: initials(&u.display_name).into(),
                                tint: rgb(avatar_color(u.id)),
                                name_color: role_color(u.role),
                                photo: extras::photo_of(u.id).0,
                                has_photo: extras::photo_of(u.id).1,
                                name: u.display_name.into(),
                                role: role_label(u.role).into(),
                                role_key: u.role.as_str().into(),
                                // Só o dono muda cargos (inclusive de outros donos).
                                can_edit_role: me == Role::Owner,
                                can_remove: other && has("delete_users") && manageable,
                                email: email.into(),
                                can_edit: has("edit_users") && (Some(u.id) == my_id || manageable),
                                can_disable: other && has("disable_users") && manageable,
                                disabled,
                            }
                        })
                        .collect();
                    w.global::<Admin>().set_members(model(rows));
                    });
                }
                2 => {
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
                            uses: format!("{}/{}", (i.max_uses.max(i.uses_left) - i.uses_left), i.max_uses.max(i.uses_left)).into(),
                            expires: i.expires_at.map(|t| expires_in(t - now)).unwrap_or_default().into(),
                        })
                        .collect();
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_smtp(smtp);
                        a.set_invites(model(rows));
                    });
                }
                3 => {
                    let roles = api.list_roles()?;
                    self.st.lock().unwrap().roles = roles.clone();
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        let q = a.get_role_search().to_lowercase();
                        a.set_roles(model(role_rows(&roles, &q)));
                    });
                }
                5 => {
                    let (cats, chans) = {
                        let s = self.st.lock().unwrap();
                        (s.categories.clone(), s.channels.clone())
                    };
                    let known: HashSet<Id> = cats.iter().map(|c| c.id).collect();
                    let mut rows: Vec<ChanRow> = Vec::new();
                    let mk = |c: &Channel| ChanRow {
                        id: c.id.to_string().into(),
                        name: c.name.clone().into(),
                        voice: c.kind == ChannelKind::Voice,
                        category: false,
                        cat_name: SharedString::new(),
                    };
                    for c in chans.iter().filter(|c| c.category_id.filter(|i| known.contains(i)).is_none()) {
                        rows.push(mk(c));
                    }
                    for cat in &cats {
                        rows.push(ChanRow {
                            id: cat.id.to_string().into(),
                            name: cat.name.to_uppercase().into(),
                            voice: false,
                            category: true,
                            cat_name: cat.name.clone().into(),

                        });
                        for c in chans.iter().filter(|c| c.category_id == Some(cat.id)) {
                            rows.push(mk(c));
                        }
                    }
                    let _ = self.ui.upgrade_in_event_loop(move |w| w.global::<Admin>().set_chans(model(rows)));
                }
6 => crate::improve::load_blocking(self, api),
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
                .map(|l| {
                    // só o visual: a ação crua (filtro e banco) continua igual
                    let (phrase, detail) = describe_log(&l.action, &l.target, &l.detail);
                    LogRow {
                        date: full_date(l.ts).into(),
                        full: full_detail(&l.action, &l.detail).into(),
                        time: dmhm(l.ts).into(),

                        actor: l.actor_name.clone().into(),
                        action: phrase.into(),
                        target: SharedString::new(),
                        detail: detail.into(),
                    }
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
            let manageable = me.role == Role::Owner || user.role == Role::Member;
            let (can_edit, can_disable, can_delete, can_roles) = if found.is_some() {
                (
                    has("edit_users") && (is_self || manageable),
                    has("disable_users") && !is_self && manageable,
                    has("delete_users") && !is_self && manageable,
                    has("manage_roles") && manageable && (!is_self || me.role == Role::Owner),
                )
            } else {
                (false, false, false, false)
            };
            let me_in_voice = c.st.lock().unwrap().voice_states.iter().any(|v| v.user.id == me.id);
            let can_volume = me_in_voice && in_voice && !is_self;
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
            let can_mute = has("mute_members") && in_voice && me_in_voice && !is_self && (user.role != Role::Owner || me.role == Role::Owner);
            let can_voice = has("move_members") && in_voice && (is_self || user.role != Role::Owner || me.role == Role::Owner) && (user.role != Role::Owner || me.role == Role::Owner);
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
                            has: t.roles.contains(&r.id),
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
                m.set_target_name(user.display_name.clone().into());
                m.set_target_initials(initials(&user.display_name).into());
                m.set_target_tint(rgb(avatar_color(user.id)));
                m.set_target_color(role_color(user.role));
                let (ph, has_ph) = extras::photo_of(user.id);
                m.set_target_photo(ph);
                m.set_target_has_photo(has_ph);
                m.set_target_role(role_label(user.role).into());
                m.set_target_online(online);
                m.set_target_email(email.into());
                m.set_target_disabled(disabled);
                m.set_can_edit(can_edit);
                m.set_can_disable(can_disable);
                m.set_can_delete(can_delete);
                m.set_can_roles(can_roles);
                m.set_can_voice(can_voice);
                m.set_can_volume(can_volume);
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
fn wire_look(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Settings>();
    {
        let c = ctx.clone();
        s.on_appearance_changed(move || {
            let Some(w) = c.ui.upgrade() else { return };
            let look = collect_look(&w);
            if let Some(u) = c.st.lock().unwrap().user.as_ref() {
                save_look(&u.username, &look);
            }
            w.global::<Theme>().set_system_dark(system_is_dark());
            w.global::<Settings>().set_accent_hex(look.accent.clone().into());
            apply_scale(&w, look.scale);
        });
        let c = ctx.clone();
        s.on_set_accent_hex(move |hex| {
            let Some(w) = c.ui.upgrade() else { return };
            match parse_hex(&hex) {
                Some(col) => {
                    w.global::<Theme>().set_accent_base(col);
                    w.global::<Settings>().set_msg("".into());
                    let look = collect_look(&w);
                    if let Some(u) = c.st.lock().unwrap().user.as_ref() {
                        save_look(&u.username, &look);
                    }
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

const ADMIN_TAB_NAMES: [&str; 7] = ["Visão geral", "Membros", "Convites", "Cargos", "Logs", "Canais", "Melhorias"];

/// Abas do painel na ordem da pessoa, só as que o cargo libera (a lista sai vazia sem o painel).
fn build_tabs(order: &[i32], hidden: &[i32], perms: &std::collections::HashSet<String>) -> Vec<TabPref> {
    let n = ADMIN_TAB_NAMES.len() as i32;
    let allowed = |i: i32| perms.contains("admin_panel") && Perm::tab(i as usize).map(|p| perms.contains(p.as_str())).unwrap_or(false);
    let mut ids: Vec<i32> = Vec::new();
    for i in order.iter().copied().chain(0..n) {
        if (0..n).contains(&i) && !ids.contains(&i) && allowed(i) {
            ids.push(i);
        }
    }
    let all_hidden = ids.iter().all(|i| hidden.contains(i));
    ids.into_iter()
        .map(|id| TabPref { id, name: ADMIN_TAB_NAMES[id as usize].into(), shown: all_hidden || !hidden.contains(&id) })
        .collect()
}

/// Aplica a lista, guarda nas preferências e garante que a aba aberta continue visível.
fn commit_tabs(c: &Ctx, w: &MainWindow, list: Vec<TabPref>) {
    let a = w.global::<Admin>();
    {
        let mut p = c.prefs.lock().unwrap();
        p.admin_tab_order = list.iter().map(|t| t.id).collect();
        p.admin_tab_hidden = list.iter().filter(|t| !t.shown).map(|t| t.id).collect();
        save_prefs(&p);
    }
    set_tabs(&a, list);
}

/// Mostra a lista de abas; se a aberta sumiu (ou o cargo mudou), vai para a primeira liberada.
fn set_tabs(a: &Admin<'_>, list: Vec<TabPref>) {
    let cur = a.get_tab();
    let first = list.iter().find(|t| t.shown).map(|t| t.id).unwrap_or(-1);
    let cur_ok = list.iter().any(|t| t.id == cur && t.shown);
    a.set_tab_prefs(model(list));
    if !cur_ok {
        a.set_tab(first);
        if first >= 0 {
            a.invoke_load(first);
        }
    }
}

fn wire_admin(window: &MainWindow, ctx: &Ctx) {
    let a = window.global::<Admin>();
    // abas do painel: ordem e visibilidade escolhidas pela pessoa (guardadas nas preferências)
    {
        let (order, hidden) = {
            let p = ctx.prefs.lock().unwrap();
            (p.admin_tab_order.clone(), p.admin_tab_hidden.clone())
        };
        let list = build_tabs(&order, &hidden, &ctx.st.lock().unwrap().perms);
        a.set_tab(list.iter().find(|t| t.shown).map(|t| t.id).unwrap_or(-1));
        a.set_tab_prefs(model(list));
        let c = ctx.clone();
        let w = window.as_weak();
        a.on_tab_move(move |i, d| {
            let Some(w) = w.upgrade() else { return };
            let mut list: Vec<TabPref> = w.global::<Admin>().get_tab_prefs().iter().collect();
            let j = i + d;
            if i < 0 || j < 0 || i as usize >= list.len() || j as usize >= list.len() {
                return;
            }
            let t = list.remove(i as usize);
            list.insert(j as usize, t);
            commit_tabs(&c, &w, list);
        });
        let c = ctx.clone();
        let w = window.as_weak();
        a.on_tab_toggle(move |i| {
            let Some(w) = w.upgrade() else { return };
            let mut list: Vec<TabPref> = w.global::<Admin>().get_tab_prefs().iter().collect();
            if list.get_mut(i as usize).is_none() {
                return;
            }
            // sempre sobra pelo menos uma aba
            let others = list.iter().enumerate().filter(|(k, t)| *k != i as usize && t.shown).count();
            let t = &mut list[i as usize];
            if t.shown && others == 0 {
                return;
            }
            t.shown = !t.shown;
            commit_tabs(&c, &w, list);
        });
    }
    {
        let c = ctx.clone();
        a.on_refresh(move |tab, action, actor| {
            let Some(api) = c.api() else { return };
            let c = c.clone();
            if !c.tab_allowed(tab) {
                return;
            }
            let (action, actor) = (action.to_string(), actor.to_string());
            thread::spawn(move || {
                // erros de rede passam em silêncio: a próxima rodada tenta de novo
                if tab == 4 {
                    let _ = c.admin_load_logs(&api, &action, &actor, false);
                } else {
                    c.admin_load(&api, tab);
                }
            });
        });
        let c = ctx.clone();
        a.on_load(move |tab| c.admin_task(move |c, api| {
            c.refresh_perms();
            // aba que o cargo não libera: o refresh_perms já levou para a primeira liberada
            if c.tab_allowed(tab) {
                c.admin_load(&api, tab)
            }
        }));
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
                        c.refresh_perms();
                        if !c.st.lock().unwrap().perms.contains("admin_panel") {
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
        // Confirmações: 1 excluir usuário, 2 excluir canal, 3 excluir cargo, 4 desativar usuário.
        let c = ctx.clone();
        a.on_confirm_run(move |kind, arg| {
            let arg = arg.to_string();
            c.admin_task(move |c, api| match kind {
                1 => match api.delete_user(&arg) {
                    Ok(()) => {
                        c.admin_load(&api, 1);
                        c.reload_members();
                        c.notify(true, "Conta removida.");
                    }
                    Err(e) => c.notify(false, e),
                },
                2 => {
                    let Ok(cid) = arg.parse::<Id>() else { return };
                    match api.delete_channel(cid) {
                        Ok(()) => {
                            let guild = c.st.lock().unwrap().cur_guild;
                            c.on_event(Event::ChannelDelete { guild_id: guild, channel_id: cid });
                            c.notify(true, "Canal excluído.");
                        }
                        Err(e) => c.notify(false, e),
                    }
                }
                3 => {
                    let Ok(rid) = arg.parse::<Id>() else { return };
                    match api.delete_role(rid) {
                        Ok(()) => {
                            c.load_base_roles(&api);
                            c.reload_members();
                            c.admin_load(&api, 3);
                            c.notify(true, "Cargo excluído.");
                        }
                        Err(e) => c.notify(false, e),
                    }
                }
                6 => crate::improve::close_batch(c, &api),
                7 => {
                    if let Ok(id) = arg.parse::<Id>() {
                        crate::improve::delete(c, &api, id);
                    }
                }
                5 => {
                    let Ok(cid) = arg.parse::<Id>() else { return };
                    match api.delete_category(cid) {
                        Ok(()) => {
                            let guild = c.st.lock().unwrap().cur_guild;
                            c.reload_layout(guild);
                            c.notify(true, "Categoria excluída.");
                        }
                        Err(e) => c.notify(false, e),
                    }
                }
                4 => match api.set_disabled(&arg, true) {
                    Ok(_) => {
                        c.admin_load(&api, 1);
                        c.notify(true, "Usuário desativado.");
                    }
                    Err(e) => c.notify(false, e),
                },
                _ => {}
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_set_disabled(move |username, disabled| {
            let username = username.to_string();
            c.admin_task(move |c, api| match api.set_disabled(&username, disabled) {
                Ok(_) => {
                    c.admin_load(&api, 1);
                    c.notify(true, if disabled { "Usuário desativado." } else { "Usuário reativado." });
                }
                Err(e) => c.notify(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_toggle_role(move |username, role_id, add| {
            let (username, Ok(rid)) = (username.to_string(), role_id.parse::<Id>()) else { return };
            c.admin_task(move |c, api| match api.assign_role(&username, rid, add) {
                Ok(u) => {
                    let mine = c.st.lock().unwrap().user.as_ref().map(|m| m.id) == Some(u.user.id);
                    if mine {
                        c.refresh_perms();
                    }
                    c.admin_load(&api, 1);
                    c.notify(true, if add { "Cargo adicionado." } else { "Cargo removido." });
                }
                Err(e) => c.notify(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_search_roles(move |q| {
            let q = q.to_lowercase();
            let rows = role_rows(&c.st.lock().unwrap().roles, &q);
            if let Some(w) = c.ui.upgrade() {
                w.global::<Admin>().set_roles(model(rows));
            }
        });
    }
    {
        let c = ctx.clone();
        a.on_open_role_editor(move |id| {
            let role = c.st.lock().unwrap().roles.iter().find(|r| r.id.to_string() == id.as_str()).cloned();
            let Some(w) = c.ui.upgrade() else { return };
            let rows: Vec<PermRow> = Perm::ALL
                .iter()
                .map(|p| PermRow {
                    key: p.as_str().into(),
                    label: p.label().into(),
                    // cargo novo: só a Visão geral já vem marcada
                    on: role.as_ref().map(|r| r.perms.iter().any(|x| x == p.as_str())).unwrap_or(*p == Perm::AdminTabOverview),
                    sub: p.is_tab(),
                })
                .collect();
            let a = w.global::<Admin>();
            a.set_role_locked(role.as_ref().map(|r| r.base == "owner").unwrap_or(false));
            a.set_perm_rows(model(rows));
            a.set_role_name(role.as_ref().map(|r| r.name.clone()).unwrap_or_default().into());
            a.set_role_color(role.as_ref().map(|r| r.color.clone()).unwrap_or_else(|| "#5865f2".into()).into());
            a.set_role_edit(id);
        });
    }
    {
        let c = ctx.clone();
        a.on_save_role(move |id, name, color| {
            let (id, name, color) = (id.to_string(), name.trim().to_string(), color.trim().to_string());
            if name.is_empty() {
                c.admin_msg(false, "Dê um nome ao cargo.");
                return;
            }
            let perms: Vec<String> = match c.ui.upgrade() {
                Some(w) => {
                    use slint::Model;
                    {
                        let rows: Vec<PermRow> = w.global::<Admin>().get_perm_rows().iter().collect();
                        let panel = rows.iter().any(|r| r.on && r.key == "admin_panel");
                        // abas só valem com o painel ligado
                        rows.iter().filter(|r| r.on && (!r.sub || panel)).map(|r| r.key.to_string()).collect()
                    }
                }
                None => return,
            };
            c.admin_task(move |c, api| {
                let r = if id == "new" {
                    api.create_role(&name, &color, perms)
                } else {
                    match id.parse::<Id>() {
                        Ok(rid) => api.update_role(rid, &name, &color, perms),
                        Err(_) => return,
                    }
                };
                match r {
                    Ok(_) => {
                        let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Admin>().set_role_edit("".into()));
                        c.load_base_roles(&api);
                        c.admin_load(&api, 3);
                        c.admin_load(&api, 1);
                        c.notify(true, "Cargo salvo.");
                    }
                    Err(e) => c.admin_msg(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_create_invite(move |uses, days| {
            let days = days.trim().parse::<i32>().ok().filter(|d| *d > 0).map(|d| d.clamp(1, 365));
            let uses = uses.trim().parse::<i32>().unwrap_or(1).clamp(1, 100);
            c.admin_task(move |c, api| match api.create_account_invite_n(uses, days) {
                Ok(i) => {
                    let link = invite_link(&api.base, &i.code);
                    let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link.clone()));
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Admin>().set_new_link(link.into()));
                    c.admin_load(&api, 2);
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
                    c.admin_load(&api, 2);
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
        a.on_revoke(move |code| {
            let code = code.to_string();
            c.admin_task(move |c, api| match api.revoke_invite(&code) {
                Ok(()) => {
                    c.admin_load(&api, 2);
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

/// Soltar um item arrastado (pessoa na call, canal ou categoria) sobre outro.
fn wire_role_members(window: &MainWindow, ctx: &Ctx) {
    let a = window.global::<Admin>();
    {
        let c = ctx.clone();
        a.on_open_role_members(move |id| {
            let Ok(rid) = id.parse::<Id>() else { return };
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.list_users() {
                    Ok(users) => {
                        let name = c.st.lock().unwrap().roles.iter().find(|r| r.id == rid).map(|r| r.name.clone()).unwrap_or_default();
                        {
                            let mut s = c.st.lock().unwrap();
                            s.role_users = users;
                            s.role_add_q.clear();
                        }
                        c.push_role_members(rid, name, true);
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_role_add_search_changed(move |q| {
            c.st.lock().unwrap().role_add_q = q.to_string();
            let Some(w) = c.ui.upgrade() else { return };
            let Ok(rid) = w.global::<Admin>().get_role_members_id().parse::<Id>() else { return };
            let rows = role_member_rows(&c.st.lock().unwrap().role_users, rid, q.as_str(), false);
            w.global::<Admin>().set_role_add_list(model(rows));
        });
    }
    for add in [false, true] {
        let c = ctx.clone();
        let handler = move |id: SharedString, username: SharedString| {
            let (Ok(rid), username) = (id.parse::<Id>(), username.to_string()) else { return };
            c.admin_task(move |c, api| {
                let res = match base_role_of(rid) {
                    Some(r) => api.set_role(&username, if add { r } else { Role::Member }).map(|_| ()),
                    None => api.assign_role(&username, rid, add).map(|_| ()),
                };
                match res {
                    Ok(()) => {
                        if let Ok(users) = api.list_users() {
                            c.st.lock().unwrap().role_users = users;
                        }
                        let name = c.st.lock().unwrap().roles.iter().find(|r| r.id == rid).map(|r| r.name.clone()).unwrap_or_default();
                        c.push_role_members(rid, name, false);
                        c.admin_load(&api, 3);
                        c.reload_members();
                        c.refresh_perms();
                        c.toast(true, if add { "Pessoa adicionada ao cargo." } else { "Pessoa removida do cargo." });
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        };
        if add {
            a.on_role_member_add(handler);
        } else {
            a.on_role_member_remove(handler);
        }
    }
}

impl Ctx {
    /// Mostra a lista de pessoas do cargo `rid` a partir das contas já carregadas.
    fn push_role_members(&self, rid: Id, name: String, open: bool) {
        let (users, q) = {
            let s = self.st.lock().unwrap();
            (s.role_users.clone(), s.role_add_q.clone())
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let members = role_member_rows(&users, rid, "", true);
            let cands = role_member_rows(&users, rid, &q, false);
            let a = w.global::<Admin>();
            if open {
                a.set_role_members_name(name.into());
                a.set_role_add_open(false);
                a.set_role_members_id(rid.to_string().into());
            }
            a.set_role_members(model(members));
            a.set_role_add_list(model(cands));
        });
    }
}

fn wire_drag(window: &MainWindow, ctx: &Ctx) {
    let c = ctx.clone();
    window.global::<Drag>().on_drop(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let d = w.global::<Drag>();
        let (kind, id, hk, hid, after) = (d.get_kind(), d.get_id().to_string(), d.get_hover_kind(), d.get_hover_id().to_string(), d.get_hover_after());
        if hk == 0 || id == hid {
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
                _ => return,
            };
            match res {
                Ok(()) => {
                    if kind != 1 {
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
                let (mic, speaker) = {
                    let p = c.prefs.lock().unwrap();
                    (p.mic.clone(), p.speaker.clone())
                };
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let s = w.global::<Settings>();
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
            s.set_current(s.get_selected());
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
