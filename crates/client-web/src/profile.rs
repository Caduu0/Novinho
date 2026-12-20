//! Perfil, cartão do membro, configurações, aparência, segurança/dispositivos e lista de membros.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;

use crate::state::*;
use crate::ui::*;

fn my_roles(c: Ctx, id: Id) -> Vec<RoleDef> {
    let roles = c.roles.get();
    let mine: Vec<Id> = c.members.get().iter().find(|m| m.user.id == id).map(|m| m.roles.clone()).unwrap_or_default();
    let mut v: Vec<RoleDef> = mine.iter().filter_map(|r| roles.iter().find(|x| x.id == *r).cloned()).collect();
    v.sort_by_key(|r| (r.base == "member", r.position));
    v
}

fn chips(roles: Vec<RoleDef>) -> impl IntoView {
    roles
        .into_iter()
        .map(|r| {
            let col = if r.color.is_empty() { "var(--mute)".to_string() } else { r.color.clone() };
            view! { <span class="chip" style=format!("color:{col};border-color:{col}")>{r.name}</span> }
        })
        .collect_view()
}

async fn change_photo(c: Ctx) {
    let r = pick_and_put(&format!("{}/me/avatar", c.base_url()), &c.tok(), "image/png,image/jpeg,image/gif").await.as_string().unwrap_or_default();
    match r.as_str() {
        "cancel" => {}
        "" => c.av_ver.update(|v| *v += 1),
        e => c.fail(e.to_string()),
    }
}

#[component]
pub fn Profile(c: Ctx) -> impl IntoView {
    let bio = RwSignal::new(String::new());
    if let Some(u) = c.user.get_untracked() {
        spawn_local(async move {
            if let Ok(v) = c.api().bio(u.id).await {
                bio.set(v["bio"].as_str().unwrap_or_default().to_string());
            }
        });
    }
    view! {
        <div class="screen">
            <Top c=c title="Meu perfil".to_string() back=Screen::Home />
            <div class="scroll">
                {move || c.user.get().map(|u| {
                    let uid = u.id;
                    view! {
                        <div class="pcard">
                            <div class="banner"></div>
                            <div class="head">
                                <button on:click=move |_| { spawn_local(change_photo(c)) } aria-label="Trocar foto"><Av c=c id=uid name=u.display_name.clone() size=84 status=true /></button>
                                <h3>{u.display_name.clone()}</h3>
                                <p class="mute small">"@"{u.username.clone()}</p>
                                <div>{move || chips(my_roles(c, uid))}</div>
                            </div>
                        </div>
                    }
                })}
                <div class="label">"SOBRE MIM"</div>
                <div class="box" style="margin-top:0">{move || if bio.get().is_empty() { "Conte algo sobre você.".to_string() } else { bio.get() }}</div>
                <div style="display:flex;gap:10px;margin-top:14px">
                    <button class="btn" on:click=move |_| c.screen.set(Screen::EditProfile)>"Editar perfil"</button>
                    <button class="btn alt" on:click=move |_| c.screen.set(Screen::Settings)>"⚙️ Configurações"</button>
                </div>
            </div>
        </div>
    }
}

#[component]
pub fn EditProfile(c: Ctx) -> impl IntoView {
    let name = RwSignal::new(c.user.get_untracked().map(|u| u.display_name).unwrap_or_default());
    let bio = RwSignal::new(String::new());
    if let Some(u) = c.user.get_untracked() {
        spawn_local(async move {
            if let Ok(v) = c.api().bio(u.id).await {
                bio.set(v["bio"].as_str().unwrap_or_default().to_string());
            }
        });
    }
    let save = move |_| {
        spawn_local(async move {
            let a = c.api();
            match a.update_me(name.get_untracked().trim()).await {
                Ok(u) => c.user.set(Some(u)),
                Err(e) => return c.fail(e),
            }
            if let Err(e) = a.put_bio(bio.get_untracked().trim()).await {
                return c.fail(e);
            }
            load_members(c).await;
            c.screen.set(Screen::Profile);
        });
    };
    view! {
        <div class="screen">
            <Top c=c title="Editar perfil".to_string() back=Screen::Profile />
            <div class="scroll">
                <button class="btn alt" style="margin-bottom:14px" on:click=move |_| { spawn_local(change_photo(c)) }>"📷 Trocar foto"</button>
                <label class="field"><span>"Nome de exibição"</span><input prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></label>
                <label class="field"><span>"Sobre mim (até 190 letras)"</span><textarea rows="4" maxlength="190" prop:value=move || bio.get() on:input=move |e| bio.set(event_target_value(&e))></textarea></label>
                <button class="btn" on:click=save>"Salvar"</button>
            </div>
        </div>
    }
}

#[component]
fn Row(icon: &'static str, title: &'static str, #[prop(optional)] sub: Option<String>, on: Callback<()>) -> impl IntoView {
    view! { <button class="li" on:click=move |_| on.run(())><span class="ic">{icon}</span><b>{title}{sub.map(|s| view! { <small>{s}</small> })}</b><span class="go">"›"</span></button> }
}

#[component]
pub fn Settings(c: Ctx) -> impl IntoView {
    let go = move |s: Screen| Callback::new(move |_| c.screen.set(s));
    let admin = move || c.perm("manage_server") || c.perm("manage_server_icon") || c.perm("manage_channels");
    view! {
        <div class="screen">
            <Top c=c title="Configurações".to_string() back=Screen::Home />
            <div class="scroll">
                {move || c.user.get().map(|u| {
                    let id = u.id;
                    view! {
                        <button class="li card" style="border-radius:var(--r)" on:click=move |_| c.screen.set(Screen::Profile)>
                            <Av c=c id=id name=u.display_name.clone() size=48 status=true />
                            <b>{u.display_name.clone()}<small>"Ver meu perfil"</small></b><span class="go">"›"</span>
                        </button>
                    }
                })}
                <div class="label">"CONTA"</div>
                <div class="card">
                    <Row icon="👤" title="Minha conta" on=go(Screen::EditProfile) />
                    <Row icon="🔐" title="Segurança e 2FA" on=go(Screen::Security) />
                    <Row icon="📱" title="Dispositivos conectados" on=go(Screen::Devices) />
                </div>
                <div class="label">"APP"</div>
                <div class="card">
                    <Row icon="🎨" title="Aparência" on=go(Screen::Appearance) />
                    <Row icon="🔔" title="Notificações" on=go(Screen::Notifications) />
                    <Row icon="🎙️" title="Voz e vídeo" on=go(Screen::Voice) />
                </div>
                <Show when=admin>
                    <div class="label">"ADMINISTRAÇÃO"</div>
                    <div class="card"><Row icon="🛡️" title="Servidor" on=go(Screen::AdminServer) /></div>
                </Show>
                <button class="btn danger" style="margin-top:10px" on:click=move |_| logout(c)>"Sair da conta"</button>
            </div>
        </div>
    }
}

#[component]
pub fn Appearance(c: Ctx) -> impl IntoView {
    let save = Callback::new(move |_| c.save_theme());
    let accents = ["#f59e0b", "#5865f2", "#10b981", "#ec4899", "#06b6d4", "#8b5cf6"];
    view! {
        <div class="screen">
            <Top c=c title="Aparência".to_string() sub="Configurações".to_string() back=Screen::Settings />
            <div class="scroll">
                <div class="label">"TEMA"</div>
                <div class="seg">
                    {[("dark", "Escuro"), ("light", "Claro"), ("auto", "Automático")].into_iter().map(|(k, l)| view! {
                        <button class:on=move || c.th_mode.get() == k on:click=move |_| { c.th_mode.set(k.to_string()); c.save_theme() }>{l}</button>
                    }).collect_view()}
                </div>
                <div class="label">"COR PRINCIPAL"</div>
                <div class="swatches">
                    {accents.into_iter().map(|a| view! {
                        <button style=format!("background:{a}") class:on=move || c.th_accent.get() == a on:click=move |_| { c.th_accent.set(a.to_string()); c.save_theme() } aria-label=a></button>
                    }).collect_view()}
                </div>
                <div class="label">"TAMANHO DO TEXTO"</div>
                <div class="card" style="padding:14px"><input type="range" min="0.85" max="1.3" step="0.05" prop:value=move || c.th_scale.get().to_string()
                    on:input=move |e| { c.th_scale.set(event_target_value(&e).parse().unwrap_or(1.0)); c.save_theme() } /></div>
                <div class="label">"MENSAGENS"</div>
                <div class="card">
                    <div class="li"><b>"Mensagens em balões"</b><Toggle on=c.th_bubbles after=save /></div>
                    <div class="li"><b>"Formato 24 horas"</b><Toggle on=c.th_h24 after=save /></div>
                    <div class="li"><b>"Cantos arredondados"</b><Toggle on=c.th_round after=save /></div>
                </div>
            </div>
        </div>
    }
}

/// Segurança e dispositivos conectados (mesma tela, como no desenho).
#[component]
pub fn Security(c: Ctx) -> impl IntoView {
    let sessions = RwSignal::new(Vec::<SessionInfo>::new());
    let keys = RwSignal::new(Vec::<PasskeyInfo>::new());
    let kerr = RwSignal::new(String::new());
    let reload = move || {
        spawn_local(async move {
            let a = c.api();
            if let Ok(s) = a.sessions().await {
                sessions.set(s);
            }
            if let Ok(k) = a.passkeys().await {
                keys.set(k);
            }
        });
    };
    reload();
    let fmt = move |s: &SessionInfo| match s.last_seen {
        Some(t) if !s.current => format!("visto {}", date(t as f64)),
        _ if s.current => "Agora".to_string(),
        _ => date(s.created_at as f64),
    };
    view! {
        <div class="screen">
            <Top c=c title="Segurança".to_string() sub="Configurações".to_string() back=Screen::Settings />
            <div class="scroll">
                <div class="label">"VERIFICAÇÃO EM 2 ETAPAS"</div>
                <div class="card">
                    <div class="li"><b>"Código no aplicativo (2FA)"<small style="color:var(--ok)">{move || if c.me.get().is_some_and(|m| m.two_factor_enabled) { "Ativado" } else { "Desativado" }}</small></b></div>
                    <div class="li"><b>"Chave de acesso (digital / Face ID / PIN)"<small>{move || format!("{} chave(s) cadastrada(s)", keys.get().len())}</small></b></div>
                </div>
                <div class="card">
                    <For each=move || keys.get() key=|k| k.id children=move |k| {
                        let id = k.id;
                        view! { <div class="li"><span class="ic">"🔑"</span><b>{k.name.clone()}</b>
                            <button class="link" on:click=move |_| { spawn_local(async move { let _ = c.api().passkey_remove(id).await; reload() }) }>"Remover"</button></div> }
                    } />
                </div>
                <Show when=move || !kerr.get().is_empty()><p class="msg-err">{move || kerr.get()}</p></Show>
                <button class="btn ghost" on:click=move |_| {
                    kerr.set(String::new());
                    spawn_local(async move {
                        match crate::auth::passkey_register(c).await {
                            Ok(()) => reload(),
                            Err(e) => kerr.set(e),
                        }
                    });
                }>"＋ Adicionar chave neste aparelho"</button>
                <div class="label">"DISPOSITIVOS CONECTADOS"</div>
                <div class="card">
                    <For each=move || sessions.get() key=|s| (s.id, s.current) children=move |s| {
                        let id = s.id;
                        let label = if s.device.is_empty() { "Dispositivo".to_string() } else { s.device.clone() };
                        let sub = fmt(&s);
                        let current = s.current;
                        view! {
                            <div class="li"><span class="ic">{if label.to_lowercase().contains("novinho") { "💻" } else { "📱" }}</span>
                                <b>{label}<small style=if current { "color:var(--ok)" } else { "" }>{sub}</small></b>
                                {(!current).then(|| view! { <button class="link" on:click=move |_| { spawn_local(async move { let _ = c.api().end_session(id).await; reload() }) }>"Sair"</button> })}
                            </div>
                        }
                    } />
                </div>
                <button class="btn danger" on:click=move |_| { spawn_local(async move { let _ = c.api().end_others().await; reload() }) }>"Sair de todos os outros dispositivos"</button>
            </div>
        </div>
    }
}

#[component]
pub fn Members(c: Ctx) -> impl IntoView {
    let (q, set_q) = signal(String::new());
    let groups = move || {
        let q = q.get().to_lowercase();
        let roles = c.roles.get();
        let mut out: Vec<(i32, String, Vec<MemberInfo>)> = vec![];
        let mut offline = vec![];
        let mut plain = vec![];
        for m in c.members.get().into_iter().filter(|m| !m.disabled && (q.is_empty() || m.user.display_name.to_lowercase().contains(&q))) {
            let online = m.online || c.online.get().contains(&m.user.id);
            if !online {
                offline.push(m);
                continue;
            }
            match top_role(c, &m).filter(|r| (r.separate && r.base != "member") || r.base == "owner") {
                Some(r) => match out.iter_mut().find(|g| g.0 == r.position) {
                    Some(g) => g.2.push(m),
                    None => out.push((r.position, r.name.to_uppercase(), vec![m])),
                },
                None => plain.push(m),
            }
        }
        let _ = roles;
        out.sort_by_key(|g| g.0);
        let mut v: Vec<(String, Vec<MemberInfo>)> = out.into_iter().map(|g| (g.1, g.2)).collect();
        if !plain.is_empty() {
            v.push(("MEMBROS".into(), plain));
        }
        if !offline.is_empty() {
            v.push(("OFFLINE".into(), offline));
        }
        v
    };
    view! {
        <div class="screen">
            <div class="top">
                <button class="ib" on:click=move |_| c.screen.set(Screen::Chat) aria-label="Voltar">"←"</button>
                <h2>{move || format!("Membros · {}", c.members.get().iter().filter(|m| !m.disabled).count())}</h2>
            </div>
            <div class="scroll" style="padding-top:0">
                <input class="search" placeholder="🔍 Buscar membro…" on:input=move |e| set_q.set(event_target_value(&e)) />
                <For each=groups key=|g| (g.0.clone(), g.1.len()) children=move |g| {
                    let title = format!("{} — {}", g.0, g.1.len());
                    view! {
                        <div class="sec">{title}</div>
                        {g.1.into_iter().map(|m| {
                            let id = m.user.id;
                            let col = member_name_color(c, id);
                            view! {
                                <button class="li" style="border:0" on:click=move |_| c.card.set(Some(id))>
                                    <Av c=c id=id name=m.user.display_name.clone() size=44 status=true />
                                    <b style=format!("color:{col}")>{m.user.display_name.clone()}<small>{move || if c.online.get().contains(&id) { "online" } else { "offline" }}</small></b>
                                </button>
                            }
                        }).collect_view()}
                    }
                } />
            </div>
        </div>
    }
}

/// Cartão do membro (toque fora para fechar). Só "Enviar mensagem".
#[component]
pub fn MemberCard(c: Ctx, id: Id) -> impl IntoView {
    let bio = RwSignal::new(String::new());
    spawn_local(async move {
        if let Ok(v) = c.api().bio(id).await {
            bio.set(v["bio"].as_str().unwrap_or_default().to_string());
        }
    });
    let info = move || c.members.get().into_iter().find(|m| m.user.id == id);
    let user = move || info().map(|m| m.user).or_else(|| c.cur_dm.get().filter(|u| u.id == id));
    let can_dm = move || c.user.get().is_some_and(|me| me.id != id) && c.people.get().iter().any(|p| p.user.id == id);
    view! {
        <div class="shade mid" on:click=move |_| c.card.set(None)>
            <div class="mcard" on:click=move |e| e.stop_propagation()>
                {move || user().map(|u| view! {
                    <div class="avt"><div style="border:6px solid var(--panel2);border-radius:50%;background:var(--panel2)"><Av c=c id=u.id name=u.display_name.clone() size=92 status=true /></div></div>
                    <h2 class="center" style="margin-top:6px">{u.display_name.clone()}</h2>
                    <p class="center mute small">"@"{u.username.clone()}</p>
                    <div class="chips">{chips(my_roles(c, id))}</div>
                    <div class="box">
                        <Show when=move || !bio.get().is_empty()><small>"SOBRE"</small><div>{move || bio.get()}</div></Show>
                        <small>"NO NOVINHO DESDE"</small>
                        <div>{move || info().map(|m| if m.joined_at > 0 { date(m.joined_at as f64) } else { "—".into() }).unwrap_or_else(|| "—".into())}</div>
                    </div>
                    <Show when=can_dm><button class="btn" on:click=move |_| { if let Some(u) = user() { open_dm_with(c, u) } }>"💬 Enviar mensagem"</button></Show>
                })}
                <p class="center mute small" style="margin-top:12px">"Toque fora para fechar"</p>
            </div>
        </div>
    }
}

fn pref_toggle(k: &'static str, def: bool) -> RwSignal<bool> {
    let on = RwSignal::new(pref(k, if def { "1" } else { "0" }) == "1");
    Effect::new(move |_| set_pref(k, if on.get() { "1" } else { "0" }));
    on
}

#[component]
pub fn Notifications(c: Ctx) -> impl IntoView {
    let state = RwSignal::new(notify_state());
    let popup = pref_toggle("n_popup", true);
    let sound = pref_toggle("n_sound", true);
    let preview = pref_toggle("n_preview", true);
    let only_mentions = pref_toggle("n_mentions", false);
    view! {
        <div class="screen">
            <Top c=c title="Notificações".to_string() sub="Configurações".to_string() back=Screen::Settings />
            <div class="scroll">
                <div class="label">"AVISOS DO NAVEGADOR"</div>
                <div class="card">
                    <div class="li"><b>"Permissão do navegador"<small>{move || match state.get().as_str() { "granted" => "Permitido", "denied" => "Bloqueado (libere nas configurações do site)", "unsupported" => "Este navegador não suporta", _ => "Ainda não pedida" }}</small></b>
                        <Show when=move || state.get() == "default"><button class="link" on:click=move |_| { spawn_local(async move { ask_notify().await; state.set(notify_state()) }) }>"Permitir"</button></Show></div>
                    <div class="li"><b>"Mostrar aviso na tela"</b><Toggle on=popup /></div>
                    <div class="li"><b>"Mostrar prévia do texto"</b><Toggle on=preview /></div>
                    <div class="li"><b>"Tocar som"</b><Toggle on=sound /></div>
                    <div class="li"><b>"Só quando me mencionarem"</b><Toggle on=only_mentions /></div>
                </div>
                <p class="mute small" style="padding:0 4px">"Os avisos funcionam enquanto o Novinho estiver aberto numa aba. Avisos com o navegador fechado (push) exigem um serviço externo e não estão ativados."</p>
            </div>
        </div>
    }
}

#[component]
pub fn VoiceSettings(c: Ctx) -> impl IntoView {
    let list = RwSignal::new(Vec::<(String, String, String)>::new());
    let mic = RwSignal::new(pref("mic", ""));
    let out = RwSignal::new(pref("out", ""));
    spawn_local(async move {
        let s = devices().await.as_string().unwrap_or_default();
        let v: Vec<serde_json::Value> = serde_json::from_str(&s).unwrap_or_default();
        list.set(v.iter().map(|d| (d["k"].as_str().unwrap_or("").to_string(), d["id"].as_str().unwrap_or("").to_string(), d["l"].as_str().unwrap_or("").to_string())).collect());
    });
    let select = move |kind: &'static str, key: &'static str, sig: RwSignal<String>| view! {
        <select on:change=move |e| { let v = event_target_value(&e); set_pref(key, &v); sig.set(v) } prop:value=move || sig.get()>
            <option value="">"Padrão do aparelho"</option>
            {move || list.get().into_iter().filter(|d| d.0 == kind).map(|d| view! { <option value=d.1.clone()>{d.2.clone()}</option> }).collect_view()}
        </select>
    };
    view! {
        <div class="screen">
            <Top c=c title="Voz e vídeo".to_string() sub="Configurações".to_string() back=Screen::Settings />
            <div class="scroll">
                <div class="label">"MICROFONE"</div>
                <div class="card" style="padding:12px">{select("audioinput", "mic", mic)}</div>
                <div class="label">"SAÍDA DE SOM"</div>
                <div class="card" style="padding:12px">{select("audiooutput", "out", out)}</div>
                <p class="mute small" style="padding:0 4px">"A mudança vale na próxima vez que você entrar numa call. Alguns navegadores (como o Safari) não deixam escolher a saída de som."</p>
            </div>
        </div>
    }
}
