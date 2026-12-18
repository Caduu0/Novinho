//! Novinho no navegador: base técnica (tela crua de teste, sem design final).
mod api;

use futures_util::StreamExt;
use gloo_net::websocket::{futures::WebSocket, Message as Ws};
use gloo_timers::future::TimeoutFuture;
use leptos::mount::mount_to_body;
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    async fn join(url: &str, token: &str, with_mic: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    async fn leave() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn who() -> String;
    #[wasm_bindgen(js_namespace = NovinhoAuth, catch)]
    async fn passkeyGet(challenge: &str, rp_id: &str, cred_ids: JsValue) -> Result<JsValue, JsValue>;
}

#[derive(Clone, Copy)]
struct Ctx {
    base: RwSignal<String>,
    token: RwSignal<Option<String>>,
    ticket: RwSignal<Option<String>>,
    user: RwSignal<Option<User>>,
    channels: RwSignal<Vec<Channel>>,
    cur: RwSignal<Option<Channel>>,
    msgs: RwSignal<Vec<Message>>,
    voice: RwSignal<Option<Id>>,
    err: RwSignal<String>,
    log: RwSignal<Vec<String>>,
    generation: RwSignal<u32>,
    /// Código vindo do link /app/convite/CODIGO (ou digitado na etapa 1).
    invite: RwSignal<Option<InvitePreview>>,
    invite_code: RwSignal<String>,
    signup: RwSignal<bool>,
    /// 2FA obrigatório ainda não ativado: chave para digitar/abrir no app autenticador.
    setup: RwSignal<Option<MfaSetupResp>>,
    /// Códigos de recuperação (mostrados uma vez); `held` = sessão que só abre depois de o usuário anotar.
    recovery: RwSignal<Vec<String>>,
    held: RwSignal<Option<AuthResp>>,
}

impl Ctx {
    fn say(&self, s: impl Into<String>) {
        self.log.update(|l| {
            l.push(s.into());
            if l.len() > 30 {
                l.remove(0);
            }
        });
    }
    fn tok(&self) -> String {
        self.token.get_untracked().unwrap_or_default()
    }
    fn base(&self) -> String {
        self.base.get_untracked()
    }
}

fn store() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn origin() -> String {
    web_sys::window().and_then(|w| w.location().origin().ok()).unwrap_or_default()
}

fn ws_url(base: &str, token: &str) -> String {
    let b = base.replacen("https://", "wss://", 1).replacen("http://", "ws://", 1);
    format!("{b}/gateway?token={token}")
}

/// Entrou: guarda a sessão, abre o WebSocket e carrega os canais.
fn signed_in(c: Ctx, mut r: AuthResp) {
    if r.token.is_some() && !r.recovery_codes.is_empty() {
        // ativou o 2FA agora: mostra os códigos de recuperação antes de entrar
        c.recovery.set(std::mem::take(&mut r.recovery_codes));
        c.setup.set(None);
        c.held.set(Some(r));
        return;
    }
    if let (Some(t), Some(u)) = (r.token, r.user) {
        if let Some(s) = store() {
            let _ = s.set_item("novinho_token", &t);
        }
        c.ticket.set(None);
        c.err.set(String::new());
        c.user.set(Some(u));
        c.token.set(Some(t.clone()));
        start_gateway(c, t);
    } else if let Some(tk) = r.ticket {
        c.say(if r.mfa_setup_required { "Esta conta precisa ativar o 2FA no app de PC antes de entrar aqui." } else { "Verificação em duas etapas." });
        c.ticket.set(Some(tk.clone()));
        if r.mfa_setup_required {
            spawn_local(async move {
                match api::setup_start(&c.base(), &tk).await {
                    Ok(s) => c.setup.set(Some(s)),
                    Err(e) => c.err.set(e),
                }
            });
        }
    }
}

fn logout(c: Ctx) {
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
    c.channels.set(vec![]);
    c.msgs.set(vec![]);
    c.cur.set(None);
}

async fn load_channels(c: Ctx) {
    let (b, t) = (c.base(), c.tok());
    match api::guilds(&b, &t).await {
        Ok(gs) => {
            let mut all = vec![];
            for g in gs {
                if let Ok(mut ch) = api::channels(&b, &t, g.id).await {
                    all.append(&mut ch);
                }
            }
            c.say(format!("{} canais carregados", all.len()));
            c.channels.set(all);
        }
        Err(e) => c.err.set(e),
    }
}

/// WebSocket de eventos (MessagePack). Reconecta sozinho; `generation` cancela laços antigos.
fn start_gateway(c: Ctx, token: String) {
    c.generation.update(|g| *g += 1);
    let me = c.generation.get_untracked();
    spawn_local(async move {
        let mut wait = 1000;
        while c.generation.get_untracked() == me {
            match WebSocket::open(&ws_url(&c.base(), &token)) {
                Ok(mut ws) => {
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
                Err(e) => c.say(format!("WebSocket: {e}")),
            }
            if c.generation.get_untracked() != me {
                return;
            }
            c.say("Conexão caiu; tentando de novo…");
            TimeoutFuture::new(wait).await;
            wait = (wait * 2).min(15_000);
        }
    });
}

async fn on_event(c: Ctx, ev: Event) {
    match ev {
        Event::Ready { user, .. } => {
            c.say(format!("Conectado como {}", user.display_name));
            c.user.set(Some(user));
            load_channels(c).await;
        }
        Event::MessageCreate(m) => {
            if c.cur.get_untracked().is_some_and(|ch| ch.id == m.channel_id) {
                c.msgs.update(|v| v.push(m));
            }
        }
        Event::MessageDelete { message_id, .. } => c.msgs.update(|v| v.retain(|m| m.id != message_id)),
        Event::MessageUpdate(m) => c.msgs.update(|v| {
            if let Some(x) = v.iter_mut().find(|x| x.id == m.id) {
                *x = m
            }
        }),
        Event::ChannelCreate(_) | Event::ChannelUpdate(_) | Event::ChannelDelete { .. } | Event::LayoutChanged { .. } => load_channels(c).await,
        Event::SessionEnded => logout(c),
        _ => {}
    }
}

fn open_channel(c: Ctx, ch: Channel) {
    c.cur.set(Some(ch.clone()));
    if ch.kind == ChannelKind::Text {
        spawn_local(async move {
            match api::messages(&c.base(), &c.tok(), ch.id).await {
                Ok(mut v) => {
                    v.sort_by_key(|m| m.id);
                    c.msgs.set(v)
                }
                Err(e) => c.err.set(e),
            }
        });
    }
}

fn join_voice(c: Ctx, id: Id) {
    spawn_local(async move {
        let (b, t) = (c.base(), c.tok());
        match api::voice_token(&b, &t, id).await {
            Ok(v) => match join(&v.url, &v.token, true).await {
                Ok(_) => {
                    let _ = api::voice_state(&b, &t, Some(id)).await;
                    c.voice.set(Some(id));
                    c.say(format!("Na call: {}", who()));
                }
                Err(e) => c.err.set(format!("voz: {}", e.as_string().unwrap_or_else(|| format!("{e:?}")))),
            },
            Err(e) => c.err.set(e),
        }
    });
}

fn leave_voice(c: Ctx) {
    spawn_local(async move {
        let _ = leave().await;
        let _ = api::voice_state(&c.base(), &c.tok(), None).await;
        c.voice.set(None);
    });
}

#[component]
fn Login(c: Ctx) -> impl IntoView {
    let (name, set_name) = signal(String::new());
    let (pass, set_pass) = signal(String::new());
    let (code, set_code) = signal(String::new());
    let go = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        c.err.set(String::new());
        spawn_local(async move {
            match api::login(&c.base(), &name.get_untracked(), &pass.get_untracked(), true).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    let verify = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(tk) = c.ticket.get_untracked() else { return };
        spawn_local(async move {
            match api::mfa_verify(&c.base(), &tk, &code.get_untracked()).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    let passkey = move |_| {
        let Some(tk) = c.ticket.get_untracked() else { return };
        spawn_local(async move {
            let b = c.base();
            let res: Result<AuthResp, String> = async {
                let begin = api::passkey_begin(&b, &tk).await?;
                let ids = serde_json::to_string(&begin.credentials).map_err(|e| e.to_string())?;
                let ids = js_sys_parse(&ids);
                let out = passkeyGet(&begin.challenge, &begin.rp_id, ids).await.map_err(|e| format!("chave: {e:?}"))?;
                let v: serde_json::Value = serde_json::from_str(&out.as_string().unwrap_or_default()).map_err(|e| e.to_string())?;
                let g = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                api::passkey_verify(&b, &PasskeyLoginReq { ticket: tk.clone(), credential_id: g("credential_id"), client_data_json: g("client_data_json"), authenticator_data: g("authenticator_data"), signature: g("signature") }).await
            }
            .await;
            match res {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    view! {
        <main><section class="col">
            <h2>"Novinho"</h2>
            <Show when=move || c.ticket.get().is_none() fallback=move || view! {
                <form class="col" on:submit=verify>
                    <input placeholder="Código de 6 dígitos" inputmode="numeric" autocomplete="one-time-code"
                        on:input=move |e| set_code.set(event_target_value(&e)) />
                    <button type="submit">"Verificar"</button>
                    <button type="button" class="alt" on:click=passkey>"Usar chave de segurança / PIN"</button>
                </form>
            }>
                <form class="col" on:submit=go>
                    <input placeholder="Usuário" autocapitalize="none" autocomplete="username" on:input=move |e| set_name.set(event_target_value(&e)) />
                    <input placeholder="Senha" type="password" autocomplete="current-password" on:input=move |e| set_pass.set(event_target_value(&e)) />
                    <input placeholder="Servidor (vazio = este site)" prop:value=move || c.base.get() on:input=move |e| c.base.set(event_target_value(&e)) />
                    <button type="submit">"Entrar"</button>
                    <button type="button" class="alt" on:click=move |_| c.signup.set(true)>"Tenho um convite"</button>
                </form>
            </Show>
            <p class="err">{move || c.err.get()}</p>
        </section></main>
    }
}

/// `/app/convite/CODIGO` -> `CODIGO`.
fn invite_from_path() -> Option<String> {
    let p = web_sys::window()?.location().pathname().ok()?;
    let code = p.split("/convite/").nth(1)?.trim_matches('/').to_string();
    (!code.is_empty() && code.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')).then_some(code)
}

/// Etapa 1: só confere o código (não gasta o convite).
async fn check_code(c: Ctx, code: String) {
    c.err.set(String::new());
    match api::invite_check(&c.base(), &code).await {
        Ok(p) => {
            c.invite_code.set(code);
            c.invite.set(Some(p));
        }
        Err(e) => {
            c.invite.set(None);
            c.err.set(e);
        }
    }
}

/// 2FA obrigatório: chave para o app autenticador (no celular o link otpauth:// abre o app direto).
#[component]
fn SetupMfa(c: Ctx) -> impl IntoView {
    let (code, set_code) = signal(String::new());
    let confirm = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(tk) = c.ticket.get_untracked() else { return };
        spawn_local(async move {
            match api::setup_confirm(&c.base(), &tk, code.get_untracked().trim()).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    view! {
        <main><section class="col">
            <h2>"Ativar verificação em duas etapas"</h2>
            <p>"Sua conta exige um app autenticador. Abra o link abaixo no celular (ou digite a chave no app) e depois digite o código de 6 dígitos."</p>
            <a href=move || c.setup.get().map(|s| s.otpauth_url).unwrap_or_default()>"Abrir no app autenticador"</a>
            <code>{move || c.setup.get().map(|s| s.secret).unwrap_or_default()}</code>
            <form class="col" on:submit=confirm>
                <input placeholder="Código de 6 dígitos" inputmode="numeric" autocomplete="one-time-code" on:input=move |e| set_code.set(event_target_value(&e)) />
                <button type="submit">"Ativar e entrar"</button>
            </form>
            <p class="err">{move || c.err.get()}</p>
        </section></main>
    }
}

#[component]
fn Recovery(c: Ctx) -> impl IntoView {
    view! {
        <main><section class="col">
            <h2>"Códigos de recuperação"</h2>
            <p>"Guarde em lugar seguro. Aparecem só esta vez."</p>
            <pre>{move || c.recovery.get().join("\n")}</pre>
            <button on:click=move |_| { c.recovery.set(vec![]); if let Some(r) = c.held.get_untracked() { c.held.set(None); signed_in(c, r) } }>"Anotei, continuar"</button>
        </section></main>
    }
}

#[component]
fn Signup(c: Ctx) -> impl IntoView {
    let (code, set_code) = signal(c.invite_code.get_untracked());
    let (name, set_name) = signal(String::new());
    let (mail, set_mail) = signal(String::new());
    let (pass, set_pass) = signal(String::new());
    let step1 = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let code = code.get_untracked().trim().to_string();
        spawn_local(async move { check_code(c, code).await });
    };
    let step2 = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        c.err.set(String::new());
        let locked = c.invite.get_untracked().and_then(|p| p.email);
        let req = RegisterReq {
            username: name.get_untracked(),
            password: pass.get_untracked(),
            invite: c.invite_code.get_untracked(),
            email: locked.unwrap_or_else(|| mail.get_untracked()),
            remember: true,
            two_factor: true,
        };
        spawn_local(async move {
            match api::register(&c.base(), &req).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    view! {
        <main><section class="col">
            <h2>"Criar conta"</h2>
            <Show when=move || c.invite.get().is_some() fallback=move || view! {
                <form class="col" on:submit=step1>
                    <p>"Etapa 1 de 2: código do convite"</p>
                    <input placeholder="Código do convite" autocapitalize="none" prop:value=move || code.get()
                        on:input=move |e| set_code.set(event_target_value(&e)) />
                    <button type="submit">"Continuar"</button>
                </form>
            }>
                <form class="col" on:submit=step2>
                    <p>"Etapa 2 de 2: convite para " <b>{move || c.invite.get().map(|p| p.server_name).unwrap_or_default()}</b></p>
                    <input placeholder="Usuário" autocapitalize="none" autocomplete="username" on:input=move |e| set_name.set(event_target_value(&e)) />
                    <Show when=move || c.invite.get().is_some_and(|p| p.email.is_none()) fallback=move || view! {
                        <input disabled prop:value=move || c.invite.get().and_then(|p| p.email).unwrap_or_default() />
                    }>
                        <input placeholder="E-mail" type="email" autocomplete="email" on:input=move |e| set_mail.set(event_target_value(&e)) />
                    </Show>
                    <input placeholder="Senha (mínimo 8)" type="password" autocomplete="new-password" on:input=move |e| set_pass.set(event_target_value(&e)) />
                    <button type="submit">"Criar conta"</button>
                </form>
            </Show>
            <button class="alt" on:click=move |_| { c.signup.set(false); c.invite.set(None); c.err.set(String::new()); }>"Já tenho conta"</button>
            <p class="err">{move || c.err.get()}</p>
        </section></main>
    }
}

/// Texto JSON -> valor JS (lista de ids das chaves).
fn js_sys_parse(s: &str) -> JsValue {
    #[wasm_bindgen]
    extern "C" {
        #[wasm_bindgen(js_namespace = JSON, js_name = parse)]
        fn parse(s: &str) -> JsValue;
    }
    parse(s)
}

#[component]
fn Chat(c: Ctx) -> impl IntoView {
    let (text, set_text) = signal(String::new());
    let send = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let (t, Some(ch)) = (text.get_untracked(), c.cur.get_untracked()) else { return };
        if t.trim().is_empty() {
            return;
        }
        set_text.set(String::new());
        spawn_local(async move {
            if let Err(e) = api::send(&c.base(), &c.tok(), ch.id, &t).await {
                c.err.set(e)
            }
        });
    };
    view! {
        <main>
            <header>
                <strong>{move || c.user.get().map(|u| u.display_name).unwrap_or_default()}</strong>
                <select on:change=move |e| {
                    let id: Id = event_target_value(&e).parse().unwrap_or(0);
                    if let Some(ch) = c.channels.get_untracked().into_iter().find(|x| x.id == id) { open_channel(c, ch) }
                }>
                    <option value="0">"Escolher canal…"</option>
                    <For each=move || c.channels.get() key=|ch| (ch.id, ch.name.clone()) children=move |ch| {
                        let icon = if ch.kind == ChannelKind::Voice { "🔊 " } else { "# " };
                        view! { <option value=ch.id.to_string()>{format!("{icon}{}", ch.name)}</option> }
                    } />
                </select>
                <button class="alt" on:click=move |_| logout(c)>"Sair"</button>
            </header>
            <Show when=move || c.cur.get().is_some_and(|ch| ch.kind == ChannelKind::Voice)>
                <section class="col">
                    <Show when=move || c.voice.get().is_some() fallback=move || view! {
                        <button on:click=move |_| if let Some(ch) = c.cur.get_untracked() { join_voice(c, ch.id) }>"Entrar na call"</button>
                    }>
                        <button on:click=move |_| leave_voice(c)>"Sair da call"</button>
                    </Show>
                </section>
            </Show>
            <div class="msgs">
                <For each=move || c.msgs.get() key=|m| (m.id, m.edited, m.content.clone()) children=|m| view! {
                    <div class="msg"><b>{m.author.display_name.clone()}</b>" "<small>{m.created_at}</small><div>{m.content.clone()}</div></div>
                } />
            </div>
            <p class="err">{move || c.err.get()}</p>
            <div class="log">{move || c.log.get().join("\n")}</div>
            <form on:submit=send>
                <input placeholder="Mensagem" prop:value=move || text.get() on:input=move |e| set_text.set(event_target_value(&e)) />
                <button type="submit">"Enviar"</button>
            </form>
        </main>
    }
}

#[component]
fn App() -> impl IntoView {
    let c = Ctx {
        base: RwSignal::new(origin()),
        token: RwSignal::new(None),
        ticket: RwSignal::new(None),
        user: RwSignal::new(None),
        channels: RwSignal::new(vec![]),
        cur: RwSignal::new(None),
        msgs: RwSignal::new(vec![]),
        voice: RwSignal::new(None),
        err: RwSignal::new(String::new()),
        log: RwSignal::new(vec![]),
        generation: RwSignal::new(0),
        invite: RwSignal::new(None),
        invite_code: RwSignal::new(String::new()),
        signup: RwSignal::new(false),
        setup: RwSignal::new(None),
        recovery: RwSignal::new(vec![]),
        held: RwSignal::new(None),
    };
    // link de convite: abre direto na etapa 2 com o código já aplicado
    if let Some(code) = invite_from_path() {
        c.signup.set(true);
        c.invite_code.set(code.clone());
        spawn_local(async move { check_code(c, code).await });
    }
    // sessão salva: tenta continuar de onde parou
    if let Some(t) = store().and_then(|s| s.get_item("novinho_token").ok().flatten()) {
        c.token.set(Some(t.clone()));
        start_gateway(c, t);
    }
    view! {
        <Show when=move || c.held.get().is_none() fallback=move || view! { <Recovery c=c /> }>
        <Show when=move || c.token.get().is_some() fallback=move || view! {
            <Show when=move || c.setup.get().is_none() fallback=move || view! { <SetupMfa c=c /> }>
                <Show when=move || c.signup.get() && c.ticket.get().is_none() fallback=move || view! { <Login c=c /> }><Signup c=c /></Show>
            </Show>
        }>
            <Chat c=c />
        </Show>
        </Show>
    }
}

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}
