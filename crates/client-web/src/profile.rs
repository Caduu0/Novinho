//! Perfil, cartão do membro, configurações, aparência, segurança/dispositivos e lista de membros.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;

use wasm_bindgen::prelude::*;

use crate::state::*;
use crate::ui::*;

pub fn my_roles(c: Ctx, id: Id) -> Vec<RoleDef> {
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
            view! { <span class="chip"><i style=format!("background:{col}")></i>{r.name}</span> }
        })
        .collect_view()
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    async fn blob_url3(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
}

async fn change_img(c: Ctx, what: &str) {
    let r = pick_and_put(&format!("{}/me/{what}", c.base_url()), &c.tok(), "image/png,image/jpeg,image/gif,image/webp").await.as_string().unwrap_or_default();
    match r.as_str() {
        "cancel" => {}
        "" => c.av_ver.update(|v| *v += 1),
        e => c.fail(e.to_string()),
    }
}

/// Banner do perfil: a imagem da pessoa ou o degradê padrão.
#[component]
pub fn Banner(c: Ctx, id: Id, #[prop(optional)] edit: bool) -> impl IntoView {
    let url = RwSignal::new(String::new());
    Effect::new(move |_| {
        let ver = c.av_ver.get();
        let (tok, base) = (c.tok(), c.base_url());
        spawn_local(async move {
            if let Ok(v) = blob_url3(&format!("{base}/users/{id}/banner"), &tok, ver).await {
                url.set(v.as_string().unwrap_or_default());
            }
        });
    });
    view! {
        <div class="banner" style=move || if url.get().is_empty() { String::new() } else { format!("background-image:url({})", url.get()) }>
            {edit.then(|| view! { <button class="cam" on:click=move |_| spawn_local(change_img(c, "banner")) aria-label="Trocar banner" title="Trocar banner"><I n="camera" class="sm" /></button> })}
        </div>
    }
}

fn joined(c: Ctx, id: Id) -> String {
    c.members.get().into_iter().find(|m| m.user.id == id).filter(|m| m.joined_at > 0).map(|m| format!("No Novinho desde {}", date(m.joined_at as f64))).unwrap_or_default()
}

/// Meu perfil: só o perfil. Nome e "Sobre mim" se editam ali mesmo; câmera na foto e no banner.
#[component]
pub fn Profile(c: Ctx) -> impl IntoView {
    let bio = RwSignal::new(String::new());
    let bio_saved = RwSignal::new(String::new());
    let name = RwSignal::new(c.user.get_untracked().map(|u| u.display_name).unwrap_or_default());
    if let Some(u) = c.user.get_untracked() {
        spawn_local(async move {
            if let Ok(v) = c.api().bio(u.id).await {
                let b = v["bio"].as_str().unwrap_or_default().to_string();
                bio.set(b.clone());
                bio_saved.set(b);
            }
        });
    }
    let save_name = move || {
        let n = name.get_untracked().trim().to_string();
        if n.is_empty() || c.user.get_untracked().is_some_and(|u| u.display_name == n) {
            return;
        }
        spawn_local(async move {
            match c.api().update_me(&n).await {
                Ok(u) => {
                    c.user.set(Some(u));
                    load_members(c).await;
                }
                Err(e) => c.fail(e),
            }
        });
    };
    let save_bio = move || {
        let b = bio.get_untracked().trim().to_string();
        if b == bio_saved.get_untracked() {
            return;
        }
        spawn_local(async move {
            match c.api().put_bio(&b).await {
                Ok(_) => bio_saved.set(b),
                Err(e) => c.fail(e),
            }
        });
    };
    view! {
        <div class="profile">
            {move || c.user.get().map(|u| {
                let uid = u.id;
                view! {
                    <div class="pcard">
                        <Banner c=c id=uid edit=true />
                        <button class="ib x" on:click=move |_| close_win(c) aria-label="Fechar"><I n="close" class="sm" /></button>
                        <div class="pav">
                            <Av c=c id=uid name=u.display_name.clone() size=88 />
                            <button class="cam small" on:click=move |_| spawn_local(change_img(c, "avatar")) aria-label="Trocar foto" title="Trocar foto"><I n="camera" class="sm" /></button>
                        </div>
                        <div class="pbody">
                            <form class="pname" on:submit=move |e| { e.prevent_default(); save_name(); focus("bio") }>
                                <input id="pname" maxlength="32" aria-label="Nome de exibição" size=move || name.get().chars().count().clamp(3, 32) prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) on:blur=move |_| save_name() />
                                <I n="pencil" class="sm mute" />
                                {move || crown_of(c, uid, "before").map(|k| view! { <span class="pcrown before"><I n=k class="sm" /></span> })}
                                {move || crown_of(c, uid, "after").map(|k| view! { <span class="pcrown after"><I n=k class="sm" /></span> })}
                            </form>
                            <div class="mute">"@"{u.username.clone()}</div>
                            <div class="chips">{move || chips(my_roles(c, uid))}</div>
                            <div class="bio">
                                <div class="sec2">"SOBRE MIM"<I n="pencil" class="xs mute" /></div>
                                <textarea id="bio" rows="3" maxlength="190" placeholder="Conte algo sobre você" prop:value=move || bio.get() on:input=move |e| bio.set(event_target_value(&e)) on:blur=move |_| save_bio()></textarea>
                            </div>
                            <div class="mute small">{move || joined(c, uid)}</div>
                        </div>
                    </div>
                }
            })}
        </div>
    }
}

#[component]
fn Row(icon: &'static str, title: &'static str, #[prop(optional)] sub: Option<String>, on: Callback<()>, #[prop(optional)] sel: Option<Signal<bool>>) -> impl IntoView {
    view! { <button class="li" class:sel=move || sel.is_some_and(|s| s.get()) on:click=move |_| on.run(())><I n=icon /><b>{title}{sub.map(|s| view! { <small>{s}</small> })}</b><I n="angle-right" class="sm go" /></button> }
}

/// Configurações: no celular, a lista e depois cada tela; no PC, uma janela com a lista à esquerda.
#[component]
pub fn SettingsWin(c: Ctx) -> impl IntoView {
    let go = move |s: Screen| Callback::new(move |_| c.screen.set(s));
    let at = move |s: &'static [Screen]| Signal::derive(move || s.contains(&c.screen.get()));
    let admin = move || c.perm("manage_server") || c.perm("manage_server_icon") || c.perm("manage_channels") || c.perm("manage_roles");
    view! {
        <div class="setwin" class:sub=move || c.screen.get() != Screen::Settings>
            <nav class="setnav">
                <Top c=c title="Configurações".to_string() back=Screen::Home />
                <div class="scroll">
                    {move || c.user.get().map(|u| {
                        let id = u.id;
                        view! {
                            <button class="li card me-row" on:click=move |_| c.screen.set(Screen::Profile)>
                                <Av c=c id=id name=u.display_name.clone() size=40 status=true />
                                <b>{u.display_name.clone()}<small>"Ver meu perfil"</small></b><I n="angle-right" class="sm go" />
                            </button>
                        }
                    })}
                    <div class="label">"CONTA"</div>
                    <div class="card">
                        <Row icon="shield" title="Segurança e 2FA" on=go(Screen::Security) sel=at(&[Screen::Security, Screen::Settings]) />
                        <Row icon="laptop" title="Dispositivos conectados" on=go(Screen::Devices) sel=at(&[Screen::Devices]) />
                    </div>
                    <div class="label">"APP"</div>
                    <div class="card">
                        <Row icon="palette" title="Aparência" on=go(Screen::Appearance) sel=at(&[Screen::Appearance]) />
                        <Row icon="bell" title="Notificações" on=go(Screen::Notifications) sel=at(&[Screen::Notifications]) />
                        <Row icon="mic" title="Voz e vídeo" on=go(Screen::Voice) sel=at(&[Screen::Voice]) />
                    </div>
                    <Show when=admin>
                        <div class="label">"ADMINISTRAÇÃO"</div>
                        <div class="card"><Row icon="crown" title="Administração" on=go(Screen::AdminServer) /></div>
                    </Show>
                    <button class="li card danger-t" on:click=move |_| logout(c)><I n="logout" /><b>"Sair da conta"</b></button>
                </div>
            </nav>
            <div class="setbody">
                {move || match c.screen.get() {
                    Screen::Appearance => view! { <Appearance c=c /> }.into_any(),
                    Screen::Notifications => view! { <Notifications c=c /> }.into_any(),
                    Screen::Voice => view! { <VoiceSettings c=c /> }.into_any(),
                    Screen::Devices => view! { <Security c=c devices=true /> }.into_any(),
                    _ => view! { <Security c=c /> }.into_any(),
                }}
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

/// Segurança (2FA e chaves de acesso) ou, com `devices`, os dispositivos conectados.
#[component]
pub fn Security(c: Ctx, #[prop(optional)] devices: bool) -> impl IntoView {
    let sessions = RwSignal::new(Vec::<SessionInfo>::new());
    let keys = RwSignal::new(Vec::<PasskeyInfo>::new());
    let kerr = RwSignal::new(String::new());
    let reload = move || {
        spawn_local(async move {
            let a = c.api();
            if devices {
                if let Ok(s) = a.sessions().await {
                    sessions.set(s);
                }
            } else if let Ok(k) = a.passkeys().await {
                keys.set(k);
            }
        });
    };
    reload();
    let fmt = move |s: &SessionInfo| match s.last_seen {
        Some(t) if !s.current => format!("Visto em {}", date(t as f64)),
        _ if s.current => "Este aparelho · agora".to_string(),
        _ => date(s.created_at as f64),
    };
    let title = if devices { "Dispositivos conectados" } else { "Segurança e 2FA" };
    view! {
        <div class="screen">
            <Top c=c title=title.to_string() sub="Configurações".to_string() back=Screen::Settings />
            <div class="scroll">
                {(!devices).then(|| view! {
                    <div class="label">"VERIFICAÇÃO EM 2 ETAPAS"</div>
                    <div class="card">
                        <div class="li"><I n="lock" /><b>"Código no aplicativo (2FA)"<small class=move || if c.me.get().is_some_and(|m| m.two_factor_enabled) { "ok" } else { "" }>{move || if c.me.get().is_some_and(|m| m.two_factor_enabled) { "Ativado" } else { "Desativado" }}</small></b></div>
                        <div class="li"><I n="key" /><b>"Chave de acesso (digital, Face ID ou PIN)"<small>{move || format!("{} chave(s) cadastrada(s)", keys.get().len())}</small></b></div>
                    </div>
                    <Show when=move || !keys.get().is_empty()>
                        <div class="label">"CHAVES CADASTRADAS"</div>
                        <div class="card">
                            <For each=move || keys.get() key=|k| k.id children=move |k| {
                                let id = k.id;
                                view! { <div class="li"><I n="key" class="mute" /><b>{k.name.clone()}</b>
                                    <button class="link" on:click=move |_| { spawn_local(async move { let _ = c.api().passkey_remove(id).await; reload() }) }>"Remover"</button></div> }
                            } />
                        </div>
                    </Show>
                    <Show when=move || !kerr.get().is_empty()><p class="msg-err">{move || kerr.get()}</p></Show>
                    <button class="btn alt" on:click=move |_| {
                        kerr.set(String::new());
                        spawn_local(async move {
                            match crate::auth::passkey_register(c).await {
                                Ok(()) => reload(),
                                Err(e) => kerr.set(e),
                            }
                        });
                    }><I n="plus" class="sm" />"Adicionar chave neste aparelho"</button>
                })}
                {devices.then(|| view! {
                    <div class="card">
                        <For each=move || sessions.get() key=|s| (s.id, s.current) children=move |s| {
                            let id = s.id;
                            let label = if s.device.is_empty() { "Dispositivo".to_string() } else { s.device.clone() };
                            let sub = fmt(&s);
                            let current = s.current;
                            let pc = label.to_lowercase().contains("windows") || label.to_lowercase().contains("novinho");
                            view! {
                                <div class="li"><I n=if pc { "laptop" } else { "id" } class="mute" />
                                    <b>{label}<small class=if current { "ok" } else { "" }>{sub}</small></b>
                                    {(!current).then(|| view! { <button class="link" on:click=move |_| { spawn_local(async move { let _ = c.api().end_session(id).await; reload() }) }>"Desconectar"</button> })}
                                </div>
                            }
                        } />
                    </div>
                    <button class="btn danger" on:click=move |_| { spawn_local(async move { let _ = c.api().end_others().await; reload() }) }><I n="logout" class="sm" />"Desconectar todos os outros"</button>
                })}
            </div>
        </div>
    }
}

#[component]
pub fn Members(c: Ctx) -> impl IntoView {
    let (q, set_q) = signal(String::new());
    view! {
        <div class="screen">
            <Top c=c title=format!("Membros · {}", c.members.get_untracked().iter().filter(|m| !m.disabled).count()) back=Screen::Chat />
            <div class="scroll members-s">
                <label class="search"><I n="search" class="sm" /><input placeholder="Buscar membro" on:input=move |e| set_q.set(event_target_value(&e)) /></label>
                <crate::home::MemberList c=c q=q />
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
    let user = move || info().map(|m| m.user).or_else(|| c.cur_dm.get().filter(|u| u.id == id)).or_else(|| c.vstates.get().into_iter().find(|s| s.user.id == id).map(|s| s.user));
    let can_dm = move || c.user.get().is_some_and(|me| me.id != id) && c.people.get().iter().any(|p| p.user.id == id);
    view! {
        <div class="shade mid" on:click=move |_| c.card.set(None)>
            <div class="mcard pcard" on:click=move |e| e.stop_propagation()>
                <Banner c=c id=id />
                <button class="ib x" on:click=move |_| c.card.set(None) aria-label="Fechar"><I n="close" class="sm" /></button>
                {move || user().map(|u| view! {
                    <div class="pav"><Av c=c id=u.id name=u.display_name.clone() size=88 status=true /></div>
                    <div class="pbody">
                        <div class="pname"><span><CName c=c id=u.id name=u.display_name.clone() /></span></div>
                        <div class="mute">"@"{u.username.clone()}</div>
                        <div class="chips">{chips(my_roles(c, id))}</div>
                        <Show when=move || !bio.get().is_empty()><div class="bio"><div class="sec2">"SOBRE MIM"</div>{move || bio.get()}</div></Show>
                        <div class="mute small">{move || joined(c, id)}</div>
                        <Show when=can_dm><button class="btn" style="margin-top:14px" on:click=move |_| { if let Some(u) = user() { open_dm_with(c, u) } }><I n="message" class="sm" />"Enviar mensagem"</button></Show>
                    </div>
                })}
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

/// Voz e vídeo: controles do próprio Novinho (aparelhos, volume, teste do microfone, câmera).
#[component]
pub fn VoiceSettings(c: Ctx) -> impl IntoView {
    let list = RwSignal::new(Vec::<(String, String, String)>::new());
    let mic = RwSignal::new(pref("mic", ""));
    let out = RwSignal::new(pref("out", ""));
    let cam = RwSignal::new(pref("cam", ""));
    let vol = RwSignal::new(pref("outvol", "100").parse::<f64>().unwrap_or(100.0));
    let echo = pref_toggle("echo", true);
    let noise = pref_toggle("noise", true);
    let agc = pref_toggle("agc", true);
    let testing = RwSignal::new(false);
    let level = RwSignal::new(0.0f64);
    let preview = RwSignal::new(false);
    spawn_local(async move {
        let s = devices().await.as_string().unwrap_or_default();
        let v: Vec<serde_json::Value> = serde_json::from_str(&s).unwrap_or_default();
        list.set(v.iter().map(|d| (d["k"].as_str().unwrap_or("").to_string(), d["id"].as_str().unwrap_or("").to_string(), d["l"].as_str().unwrap_or("").to_string())).collect());
    });
    // ao sair da tela, desliga o teste e a prévia
    on_cleanup(move || {
        spawn_local(async move {
            let _ = mic_test(false).await;
            let _ = cam_preview("campv", false).await;
        });
    });
    let run_test = move |_| {
        let on = !testing.get_untracked();
        spawn_local(async move {
            let ok = mic_test(on).await.as_bool().unwrap_or(false);
            if on && !ok {
                return c.fail("Não consegui abrir o microfone. Libere o acesso no navegador.");
            }
            testing.set(on);
            while on && testing.try_get_untracked() == Some(true) {
                level.set(mic_level());
                gloo_timers::future::TimeoutFuture::new(80).await;
            }
            let _ = level.try_set(0.0);
        });
    };
    let run_preview = move |_| {
        let on = !preview.get_untracked();
        spawn_local(async move {
            let ok = cam_preview("campv", on).await.as_bool().unwrap_or(false);
            if on && !ok {
                return c.fail("Não consegui abrir a câmera. Libere o acesso no navegador.");
            }
            preview.set(on);
        });
    };
    let select = move |kind: &'static str, key: &'static str, sig: RwSignal<String>, live: &'static str| view! {
        <label class="dsel">
            <select on:change=move |e| {
                let v = event_target_value(&e);
                set_pref(key, &v);
                sig.set(v.clone());
                if !live.is_empty() { spawn_local(async move { switch_device(live, &v).await }) }
                if kind == "audioinput" && testing.get_untracked() { spawn_local(async move { let _ = mic_test(true).await; }) }
                if kind == "videoinput" && preview.get_untracked() { spawn_local(async move { let _ = cam_preview("campv", true).await; }) }
            } prop:value=move || sig.get()>
                <option value="">"Padrão do aparelho"</option>
                {move || list.get().into_iter().filter(|d| d.0 == kind).map(|d| view! { <option value=d.1.clone() selected=sig.get_untracked() == d.1>{d.2.clone()}</option> }).collect_view()}
            </select>
            <I n="angle-small-down" class="sm" />
        </label>
    };
    let has_out = move || list.get().iter().any(|d| d.0 == "audiooutput");
    view! {
        <div class="screen">
            <Top c=c title="Voz e vídeo".to_string() sub="Configurações".to_string() back=Screen::Settings />
            <div class="scroll">
                <div class="ctl">
                    <div class="ctlh"><I n="mic" class="sm" /><b>"Microfone"</b></div>
                    {select("audioinput", "mic", mic, "audioinput")}
                    <div class="meter"><i style=move || format!("width:{:.0}%", level.get() * 100.0)></i></div>
                    <button class="btn alt sm" on:click=run_test>{move || if testing.get() { "Parar teste" } else { "Testar microfone" }}</button>
                    <div class="li"><b>"Cancelamento de eco"</b><Toggle on=echo /></div>
                    <div class="li"><b>"Redução de ruído"</b><Toggle on=noise /></div>
                    <div class="li"><b>"Volume automático do microfone"</b><Toggle on=agc /></div>
                </div>
                <div class="ctl">
                    <div class="ctlh"><I n="headphones" class="sm" /><b>"Fone / saída de som"</b></div>
                    <Show when=has_out fallback=|| view! { <p class="mute small">"Este navegador não deixa escolher a saída de som; usa a do aparelho."</p> }>
                        {select("audiooutput", "out", out, "audiooutput")}
                    </Show>
                    <div class="volrow"><I n="volume-low" class="sm mute" />
                        <input type="range" min="0" max="100" step="1" prop:value=move || vol.get().to_string()
                            on:input=move |e| { let v: f64 = event_target_value(&e).parse().unwrap_or(100.0); vol.set(v); set_pref("outvol", &v.to_string()); set_volume(v / 100.0) } />
                        <span class="mute small">{move || format!("{:.0}%", vol.get())}</span></div>
                </div>
                <div class="ctl">
                    <div class="ctlh"><I n="camera" class="sm" /><b>"Câmera"</b></div>
                    {select("videoinput", "cam", cam, "videoinput")}
                    <div id="campv" class="campv" class:on=move || preview.get()></div>
                    <button class="btn alt sm" on:click=run_preview>{move || if preview.get() { "Desligar prévia" } else { "Ver prévia da câmera" }}</button>
                </div>
                <p class="mute small" style="padding:0 4px">"Os aparelhos escolhidos valem na hora, inclusive durante uma call. Eco, ruído e volume automático valem na próxima vez que o microfone ligar."</p>
            </div>
        </div>
    }
}
