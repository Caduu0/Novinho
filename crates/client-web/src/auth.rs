//! Telas de entrada: login, cadastro em 2 etapas (com link de convite), 2FA e códigos de recuperação.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::api;
use crate::state::{signed_in, Ctx};
use crate::ui::I;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoAuth, catch)]
    async fn passkeyGet(challenge: &str, rp_id: &str, cred_ids: JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoAuth, catch)]
    async fn passkeyCreate(challenge: &str, rp_id: &str, user_id: &str, user_name: &str, cred_ids: JsValue) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = JSON, js_name = parse)]
    fn json_parse(s: &str) -> JsValue;
}

/// Pede a chave ao aparelho (digital, Face ID, PIN) e conclui o login da 2ª etapa.
pub async fn passkey_login(c: Ctx, tk: String) {
    let b = c.base_url();
    let res: Result<AuthResp, String> = async {
        let begin = api::passkey_begin(&b, &tk).await?;
        let ids = json_parse(&serde_json::to_string(&begin.credentials).map_err(|e| e.to_string())?);
        let out = passkeyGet(&begin.challenge, &begin.rp_id, ids).await.map_err(|_| "A chave de segurança foi cancelada ou não está disponível.".to_string())?;
        let v: serde_json::Value = serde_json::from_str(&out.as_string().unwrap_or_default()).map_err(|e| e.to_string())?;
        let g = |k: &str| v[k].as_str().unwrap_or_default().to_string();
        api::passkey_verify(&b, &PasskeyLoginReq { ticket: tk.clone(), credential_id: g("credential_id"), client_data_json: g("client_data_json"), authenticator_data: g("authenticator_data"), signature: g("signature") }).await
    }
    .await;
    match res {
        Ok(r) => signed_in(c, r),
        Err(e) => c.err.set(e),
    }
}

/// Cadastra a digital / Face ID / PIN deste aparelho como chave de acesso.
pub async fn passkey_register(c: Ctx) -> Result<(), String> {
    let a = c.api();
    let begin = a.passkey_reg_begin().await?;
    let ids = json_parse(&serde_json::to_string(&begin.credentials).map_err(|e| e.to_string())?);
    let out = passkeyCreate(&begin.challenge, &begin.rp_id, &begin.user_id, &begin.user_name, ids).await
        .map_err(|_| "O cadastro da chave foi cancelado ou este aparelho não suporta (precisa de HTTPS).".to_string())?;
    let v: serde_json::Value = serde_json::from_str(&out.as_string().unwrap_or_default()).map_err(|e| e.to_string())?;
    let g = |k: &str| v[k].as_str().unwrap_or_default().to_string();
    a.passkey_reg_finish(&PasskeyFinishReq { challenge: begin.challenge.clone(), client_data_json: g("client_data_json"), attestation_object: g("attestation_object"), name: "Este navegador".into(), kind: "phone".into() }).await?;
    Ok(())
}

/// `/app/convite/CODIGO` -> `CODIGO`.
pub fn invite_from_path() -> Option<String> {
    let p = web_sys::window()?.location().pathname().ok()?;
    let code = p.split("/convite/").nth(1)?.trim_matches('/').to_string();
    (!code.is_empty() && code.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')).then_some(code)
}

/// Etapa 1: só confere o código (não gasta o convite).
pub async fn check_code(c: Ctx, code: String) {
    c.err.set(String::new());
    match api::invite_check(&c.base_url(), &code).await {
        Ok(p) => {
            c.invite_code.set(code);
            c.invite.set(Some(p));
        }
        Err(e) => {
            c.invite.set(None);
            c.err.set(if e == "não encontrado" { "Código inválido ou já usado. Confira com quem te convidou.".into() } else { e });
        }
    }
}

/// A logo do site. Para trocar, basta trocar as imagens `web/icon-*.png` (este é o único lugar que aponta para ela).
pub const LOGO: &str = "/app/icon-512.png";

/// Logo da barra do topo (18 px): em tela comum usa o desenho próprio para tamanho pequeno; em alta densidade, o grande.
pub fn logo_topo() -> impl IntoView {
    view! { <picture><source media="(max-resolution: 1.75dppx)" srcset="/app/favicon-32.png" /><img src=LOGO alt="" /></picture> }
}

/// Moldura das telas de entrada: a arte do app de um lado e o formulário do outro (no celular, em cima e embaixo).
#[component]
fn Frame(#[prop(optional, into)] small: Signal<bool>, children: Children) -> impl IntoView {
    view! {
        <div class="top0">{logo_topo()}"Novinho"</div>
        <div class="auth">
            <div class="art" class:s=move || small.get()><span class="ver">{concat!("versão ", env!("CARGO_PKG_VERSION"))}</span>
                <div class="br"><img src=LOGO alt="" /><b>"Novinho"</b><p>"Conversa, call e transmissão com a sua turma, num servidor que é só de vocês."</p></div></div>
            <div class="form"><div>{children()}</div></div>
        </div>
    }
}

/// Aviso vermelho embaixo do campo.
#[component]
fn ErrMsg(c: Ctx) -> impl IntoView {
    view! { <Show when=move || !c.err.get().is_empty()><p class="msg-err" role="alert">{move || c.err.get()}</p></Show> }
}

/// Campo com ícone; o de senha ganha o olho para mostrar o que foi digitado.
#[component]
fn Input(ic: &'static str, v: RwSignal<String>, #[prop(default = "text")] kind: &'static str, #[prop(default = "off")] auto: &'static str, #[prop(optional)] ph: &'static str, #[prop(optional)] bad: Option<Signal<bool>>) -> impl IntoView {
    let shown = RwSignal::new(false);
    let pass = kind == "password";
    view! {
        <span class="in" class:bad=move || bad.is_some_and(|b| b.get())><I n=ic class="sm" />
            <input type=move || if pass && shown.get() { "text" } else { kind } placeholder=ph autocapitalize="none" autocomplete=auto prop:value=move || v.get() on:input=move |e| v.set(event_target_value(&e)) />
            {pass.then(|| view! { <button type="button" class="eye" class:on=move || shown.get() on:click=move |_| shown.update(|s| *s = !*s) aria-label="Mostrar a senha" title="Mostrar a senha">{move || view! { <I n=if shown.get() { "eye-off" } else { "eye" } class="sm" /> }}</button> })}
        </span>
    }
}

/// Código de 6 dígitos em caixinhas. É um campo só (com as caixas desenhadas atrás), para o celular
/// poder preencher sozinho; aceita também o código de recuperação, mais comprido, num campo comum.
#[component]
pub fn CodeBox(v: RwSignal<String>, #[prop(optional)] long: Option<Signal<bool>>) -> impl IntoView {
    let long = move || long.is_some_and(|l| l.get());
    view! {
        <Show when=long fallback=move || view! {
            <label class="code">
                {(0..6).map(|i| view! { <i class:f=move || v.get().chars().count().min(5) == i>{move || v.get().chars().nth(i).map(String::from).unwrap_or_default()}</i> }).collect_view()}
                <input inputmode="numeric" autocomplete="one-time-code" maxlength="6" aria-label="Código de 6 dígitos" prop:value=move || v.get()
                    on:input=move |e| { let t: String = event_target_value(&e).chars().filter(|c| c.is_ascii_digit()).take(6).collect(); v.set(t) } />
            </label>
        }>
            <div class="codel"><Input ic="key" v=v /></div>
        </Show>
    }
}

fn login_err(e: String) -> String {
    if e == "não autenticado" { "Usuário ou senha incorretos.".into() } else { e }
}

#[component]
pub fn Login(c: Ctx) -> impl IntoView {
    let (name, pass) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let keep = RwSignal::new(true);
    let busy = RwSignal::new(false);
    let forgot = RwSignal::new(false);
    let go = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        if busy.get_untracked() { return }
        c.err.set(String::new());
        busy.set(true);
        spawn_local(async move {
            let r = api::login(&c.base_url(), &name.get_untracked(), &pass.get_untracked(), keep.get_untracked()).await;
            busy.try_set(false);
            match r {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(login_err(e)),
            }
        });
    };
    let bio = move |_| {
        c.err.set(String::new());
        let (n, p) = (name.get_untracked(), pass.get_untracked());
        if n.trim().is_empty() || p.is_empty() {
            c.err.set("Preencha usuário e senha e toque de novo: a digital / Face ID confirma a segunda etapa.".into());
            return;
        }
        spawn_local(async move {
            match api::login(&c.base_url(), &n, &p, keep.get_untracked()).await {
                Ok(r) if r.passkey && r.ticket.is_some() => {
                    let tk = r.ticket.clone().unwrap();
                    c.ticket.set(Some(tk.clone()));
                    passkey_login(c, tk).await;
                }
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(login_err(e)),
            }
        });
    };
    view! {
        <Frame>
            <Show when=move || !forgot.get() fallback=move || view! { <Forgot c=c back=Callback::new(move |_| { c.err.set(String::new()); forgot.set(false) }) /> }>
                <h1>"Bem-vindo de volta"</h1><p class="sub">"Entre para continuar de onde parou."</p>
                <form on:submit=go>
                    <label><span class="lb" style="margin-top:0">"Usuário ou e-mail"</span><Input ic="id" v=name auto="username" /></label>
                    <label><span class="lb">"Senha"</span><Input ic="lock" v=pass kind="password" auto="current-password" /></label>
                    <ErrMsg c=c />
                    <div class="rw"><button type="button" class="kp" role="checkbox" aria-checked=move || keep.get().to_string() on:click=move |_| keep.update(|k| *k = !*k)><i class="ck" class:off=move || !keep.get()><I n="check-mark" class="xs" /></i>"Manter logado (30 dias)"</button>
                        <button type="button" class="lk" on:click=move |_| { c.err.set(String::new()); forgot.set(true) }>"Esqueci a senha"</button></div>
                    <button class="btn" type="submit" disabled=move || busy.get()>{move || if busy.get() { "Entrando…" } else { "Entrar" }}</button>
                </form>
                <div class="or">"ou"</div>
                <button class="btn ghost" on:click=bio><I n="key" class="sm" />"Entrar com digital / Face ID"</button>
                <p class="foot">"Ainda não tem conta? "<button class="lk" on:click=move |_| { c.err.set(String::new()); c.signup.set(true) }>"Tenho um convite"</button></p>
            </Show>
        </Frame>
    }
}

/// "Esqueci a senha": o servidor manda um link por e-mail (a página do link já existe no servidor).
#[component]
fn Forgot(c: Ctx, back: Callback<()>) -> impl IntoView {
    let mail = RwSignal::new(String::new());
    let (busy, sent) = (RwSignal::new(false), RwSignal::new(false));
    let go = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let m = mail.get_untracked().trim().to_string();
        if !m.contains('@') {
            c.err.set("Digite o e-mail da sua conta.".into());
            return;
        }
        if busy.get_untracked() { return }
        c.err.set(String::new());
        busy.set(true);
        spawn_local(async move {
            let r = api::forgot(&c.base_url(), &m).await;
            busy.try_set(false);
            match r {
                Ok(()) => { sent.try_set(true); }
                Err(e) => c.err.set(e),
            }
        });
    };
    view! {
        <h1>"Esqueceu a senha?"</h1><p class="sub">"Digite o e-mail da sua conta. Mandamos um link para você criar uma senha nova."</p>
        <Show when=move || !sent.get() fallback=|| view! { <p class="msg-ok">"Se este e-mail tiver uma conta, o link chega em instantes. Confira também a caixa de spam."</p> }>
            <form on:submit=go>
                <label><span class="lb" style="margin-top:0">"E-mail"</span><Input ic="mail" v=mail kind="email" auto="email" /></label>
                <ErrMsg c=c />
                <button class="btn mt" type="submit" disabled=move || busy.get()>{move || if busy.get() { "Enviando…" } else { "Enviar link" }}</button>
            </form>
        </Show>
        <p class="foot"><button class="lk" on:click=move |_| back.run(())>"Voltar ao login"</button></p>
    }
}

/// 2ª etapa do login: código do app autenticador ou do e-mail, ou chave de segurança (digital, Face ID, PIN).
#[component]
pub fn Verify(c: Ctx) -> impl IntoView {
    let code = RwSignal::new(String::new());
    let rec = RwSignal::new(false);
    let (sending, set_sending) = signal(false);
    let (sent, set_sent) = signal(false);
    let verify = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(tk) = c.ticket.get_untracked() else { return };
        c.err.set(String::new());
        spawn_local(async move {
            match api::mfa_verify(&c.base_url(), &tk, code.get_untracked().trim()).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    let passkey = move |_| {
        let Some(tk) = c.ticket.get_untracked() else { return };
        spawn_local(async move { passkey_login(c, tk).await });
    };
    let by_mail = move |_| {
        let Some(tk) = c.ticket.get_untracked() else { return };
        if sending.get_untracked() {
            return;
        }
        c.err.set(String::new());
        set_sent.set(false);
        set_sending.set(true);
        spawn_local(async move {
            let r = api::mfa_send_email(&c.base_url(), &tk).await;
            // a pessoa pode ter voltado ao login enquanto o e-mail saía
            if c.ticket.get_untracked().as_deref() != Some(tk.as_str()) {
                return;
            }
            set_sending.set(false);
            match r {
                Ok(()) => set_sent.set(true),
                Err(e) => c.err.set(e),
            }
        });
    };
    view! {
        <Frame>
            <h1>"Confirme que é você"</h1>
            <p class="sub">{move || if rec.get() { "Digite um dos seus códigos de recuperação." } else { "Digite o código de 6 dígitos do seu app autenticador." }}</p>
            <form on:submit=verify>
                <CodeBox v=code long=rec.into() />
                <ErrMsg c=c />
                <Show when=move || sent.get()><p class="msg-ok">"Enviamos um código de 6 dígitos para o e-mail da conta. Digite-o acima."</p></Show>
                <button class="btn" type="submit">"Verificar"</button>
            </form>
            <div class="or">"ou"</div>
            <button class="btn ghost" on:click=passkey><I n="key" class="sm" />"Digital / Face ID / PIN"</button>
            <button class="btn ghost mt1" disabled=move || sending.get() on:click=by_mail>
                <I n="mail" class="sm" />{move || if sending.get() { "Enviando…" } else { "Receber código por e-mail" }}</button>
            <p class="foot"><button class="lk" on:click=move |_| { code.set(String::new()); c.err.set(String::new()); rec.update(|r| *r = !*r) }>{move || if rec.get() { "Usar o código de 6 dígitos" } else { "Usar código de recuperação" }}</button></p>
            <p class="foot f2"><button class="lk" on:click=move |_| { c.ticket.set(None); c.err.set(String::new()) }>"Voltar ao login"</button></p>
        </Frame>
    }
}

#[component]
pub fn Signup(c: Ctx) -> impl IntoView {
    let code = RwSignal::new(c.invite_code.get_untracked());
    let (name, mail, pass) = (RwSignal::new(String::new()), RwSignal::new(String::new()), RwSignal::new(String::new()));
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
            match api::register(&c.base_url(), &req).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    let to_login = move |_| {
        c.err.set(String::new());
        c.invite.set(None);
        c.signup.set(false);
    };
    let to_step1 = move |_| {
        c.err.set(String::new());
        c.invite_link.set(false);
        c.invite.set(None);
    };
    let on_step2 = Signal::derive(move || c.invite.get().is_some());
    view! {
        <Frame small=on_step2>
            <Show when=move || on_step2.get() fallback=move || view! {
                <h1>"Você tem um convite?"</h1><p class="sub s0">"Etapa 1 de 2 · código do convite"</p>
                <div class="steps"><i class="on"></i><i></i></div>
                <p>"O Novinho é só por convite. Digite o código que você recebeu."</p>
                <form on:submit=step1>
                    <label><span class="lb">"Código do convite"</span><Input ic="mail" v=code bad=Signal::derive(move || !c.err.get().is_empty()) /></label>
                    <ErrMsg c=c />
                    <button class="btn mt" type="submit">"Continuar"</button>
                </form>
                <p class="foot">"Já tem conta? "<button class="lk" on:click=to_login>"Entrar"</button></p>
            }>
                <h1>"Criar sua conta"</h1><p class="sub s0">"Etapa 2 de 2 · convite aceito"</p>
                <div class="steps"><i class="on"></i><i class="on"></i></div>
                {move || c.invite.get().map(|p| { let who = p.inviter.clone().filter(|n| !n.is_empty()); view! {
                    <div class="inv"><span class="av" style="width:38px;height:38px;font-size:16px;background:#f5b324">{crate::ui::initials(who.as_deref().unwrap_or(&p.server_name))}</span>
                        <span><b>{match &who { Some(n) => format!("{n} te convidou"), None => "Convite aceito".to_string() }}</b><small>{format!("para o servidor {} · código {}", p.server_name, c.invite_code.get())}</small></span></div>
                } })}
                <form on:submit=step2>
                    <label><span class="lb">"Nome de usuário"</span><Input ic="id" v=name auto="username" /></label>
                    <p class="hint">{move || { let n = name.get().trim().to_lowercase(); if n.is_empty() { "É único e é por ele que chamam você com @".to_string() } else { format!("É único e aparece como @{n}") } }}</p>
                    <span class="lb">"E-mail"</span>
                    {move || match c.invite.get().and_then(|p| p.email) {
                        // convite preso a um e-mail: não dá para trocar
                        Some(m) => view! { <span class="in lkd"><I n="mail" class="sm" /><input disabled aria-label="E-mail" prop:value=m /><I n="lock" class="xs" /></span> }.into_any(),
                        None => view! { <Input ic="mail" v=mail kind="email" auto="email" ph="voce@email.com" /> }.into_any(),
                    }}
                    <label><span class="lb">"Senha"</span><Input ic="lock" v=pass kind="password" auto="new-password" /></label>
                    <p class="hint">"Mínimo de 8 caracteres"</p>
                    <ErrMsg c=c />
                    <button class="btn mt1" type="submit">"Criar conta"</button>
                </form>
                <p class="foot">"Código errado? "<button class="lk" on:click=to_step1>"Voltar à etapa 1"</button></p>
            </Show>
        </Frame>
    }
}

/// 2FA obrigatório: chave para o app autenticador (no celular o link otpauth:// abre o app direto).
#[component]
pub fn SetupMfa(c: Ctx) -> impl IntoView {
    let code = RwSignal::new(String::new());
    let confirm = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(tk) = c.ticket.get_untracked() else { return };
        c.err.set(String::new());
        spawn_local(async move {
            match api::setup_confirm(&c.base_url(), &tk, code.get_untracked().trim()).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    view! {
        <Frame small=Signal::derive(|| true)>
            <h1>"Ative a verificação em duas etapas"</h1>
            <p class="sub">"Sua conta exige um app autenticador. Abra o link abaixo no celular, ou digite a chave no app, e depois digite o código de 6 dígitos."</p>
            {move || c.setup.get().map(|s| view! { <SetupKey s=s /> })}
            <form on:submit=confirm>
                <span class="lb">"Código de 6 dígitos"</span>
                <CodeBox v=code />
                <ErrMsg c=c />
                <button class="btn" type="submit">"Ativar e entrar"</button>
            </form>
        </Frame>
    }
}

/// Link e chave para cadastrar no app autenticador.
#[component]
pub fn SetupKey(s: MfaSetupResp) -> impl IntoView {
    let key = s.secret.clone();
    view! {
        <a class="btn ghost" href=s.otpauth_url><I n="mobile" class="sm" />"Abrir no app autenticador"</a>
        <div class="keyb"><span><small>"Chave para digitar no app"</small><code>{s.secret.clone()}</code></span>
            <button type="button" class="ib" on:click=move |_| crate::ui::copy_text(&key) aria-label="Copiar a chave" title="Copiar a chave"><I n="copy" class="sm" /></button></div>
    }
}

#[component]
pub fn Recovery(c: Ctx) -> impl IntoView {
    view! {
        <Frame small=Signal::derive(|| true)>
            <h1>"Códigos de recuperação"</h1>
            <p class="sub">"Guarde em lugar seguro. Se perder o app autenticador, eles são o único jeito de entrar. Aparecem só esta vez."</p>
            <pre class="recs">{move || c.recovery.get().join("\n")}</pre>
            <button class="btn ghost mt1" on:click=move |_| crate::ui::copy_text(&c.recovery.get_untracked().join("\n"))><I n="copy" class="sm" />"Copiar códigos"</button>
            <button class="btn mt1" on:click=move |_| { c.recovery.set(vec![]); if let Some(r) = c.held.get_untracked() { c.held.set(None); signed_in(c, r) } }>"Anotei, continuar"</button>
        </Frame>
    }
}
