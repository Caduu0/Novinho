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

#[component]
pub fn Login(c: Ctx) -> impl IntoView {
    let (name, set_name) = signal(String::new());
    let (pass, set_pass) = signal(String::new());
    let go = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        c.err.set(String::new());
        spawn_local(async move {
            match api::login(&c.base_url(), &name.get_untracked(), &pass.get_untracked(), true).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(if e == "não autenticado" { "Usuário ou senha incorretos.".into() } else { e }),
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
            match api::login(&c.base_url(), &n, &p, true).await {
                Ok(r) if r.passkey && r.ticket.is_some() => {
                    let tk = r.ticket.clone().unwrap();
                    c.ticket.set(Some(tk.clone()));
                    passkey_login(c, tk).await;
                }
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(if e == "não autenticado" { "Usuário ou senha incorretos.".into() } else { e }),
            }
        });
    };
    view! {
        <div class="screen auth"><div class="scroll">
            <div class="logo">"N"</div>
            <h1 class="center">"Novinho"</h1>
            <p class="center mute" style="margin:6px 0 28px">"Converse. Chame a galera. Simples."</p>
            <form on:submit=go>
                <label class="field"><span>"E-mail ou usuário"</span>
                    <input autocapitalize="none" autocomplete="username" on:input=move |e| set_name.set(event_target_value(&e)) /></label>
                <label class="field"><span>"Senha"</span>
                    <input type="password" autocomplete="current-password" on:input=move |e| set_pass.set(event_target_value(&e)) /></label>
                <Show when=move || !c.err.get().is_empty()><p class="msg-err">{move || c.err.get()}</p></Show>
                <button class="btn" type="submit">"Entrar"</button>
            </form>
            <p class="sep">"ou"</p>
            <button class="btn ghost" on:click=bio><I n="key" class="sm" />"Entrar com digital / Face ID"</button>
            <div class="spacer"></div>
            <p class="center mute" style="margin:28px 0 8px">"Não tem conta? "
                <button class="link" on:click=move |_| { c.err.set(String::new()); c.signup.set(true) }>"Criar conta"</button></p>
        </div></div>
    }
}

/// 2ª etapa do login: código do app autenticador ou do e-mail, ou chave de segurança (digital, Face ID, PIN).
#[component]
pub fn Verify(c: Ctx) -> impl IntoView {
    let (code, set_code) = signal(String::new());
    let (sending, set_sending) = signal(false);
    let (sent, set_sent) = signal(false);
    let verify = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(tk) = c.ticket.get_untracked() else { return };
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
        <div class="screen auth"><div class="scroll">
            <div class="logo">"N"</div>
            <h2 class="center">"Verificação em duas etapas"</h2>
            <p class="center mute" style="margin:8px 0 24px">"Digite o código de 6 dígitos do seu app autenticador."</p>
            <form on:submit=verify>
                <label class="field code"><span>"Código"</span>
                    <input inputmode="numeric" autocomplete="one-time-code" on:input=move |e| set_code.set(event_target_value(&e)) /></label>
                <Show when=move || !c.err.get().is_empty()><p class="msg-err">{move || c.err.get()}</p></Show>
                <Show when=move || sent.get()><p class="msg-ok">"Enviamos um código de 6 dígitos para o e-mail da conta. Digite-o acima."</p></Show>
                <button class="btn" type="submit">"Verificar"</button>
            </form>
            <p class="sep">"ou"</p>
            <button class="btn ghost" on:click=passkey><I n="key" class="sm" />"Entrar com digital / Face ID / PIN"</button>
            <button class="btn ghost" style="margin-top:12px" disabled=move || sending.get() on:click=by_mail>
                <I n="mail" class="sm" />{move || if sending.get() { "Enviando…" } else { "Receber código por e-mail" }}</button>
            <div class="spacer"></div>
            <button class="link" style="margin:20px" on:click=move |_| { c.ticket.set(None); c.err.set(String::new()) }>"Voltar"</button>
        </div></div>
    }
}

#[component]
pub fn Signup(c: Ctx) -> impl IntoView {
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
            match api::register(&c.base_url(), &req).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    let back = move |_| {
        c.err.set(String::new());
        if c.invite.get_untracked().is_some() && !c.invite_link.get_untracked() {
            c.invite.set(None);
        } else {
            c.invite.set(None);
            c.signup.set(false);
        }
    };
    let on_step2 = move || c.invite.get().is_some();
    view! {
        <div class="screen auth">
            <div class="top" style="background:none;border:0">
                <button class="ib" on:click=back aria-label="Voltar"><I n="arrow-left" /></button><h2>"Criar conta"</h2>
            </div>
            <div class="scroll">
                <div class="steps"><i class="on"></i><i class:on=on_step2></i></div>
                <p class="mute small" style="margin-bottom:18px">{move || if on_step2() { "Etapa 2 de 2" } else { "Etapa 1 de 2" }}</p>
                <Show when=on_step2 fallback=move || view! {
                    <h1>"Você tem um convite?"</h1>
                    <p class="mute" style="margin:8px 0 22px">"O Novinho é só por convite. Digite o código que você recebeu."</p>
                    <form on:submit=step1>
                        <label class="field code" class:bad=move || !c.err.get().is_empty()><span>"Código de convite"</span>
                            <input autocapitalize="none" autocomplete="off" prop:value=move || code.get() on:input=move |e| set_code.set(event_target_value(&e)) /></label>
                        <Show when=move || !c.err.get().is_empty()><p class="msg-err">{move || c.err.get()}</p></Show>
                        <button class="btn" type="submit">"Continuar"</button>
                    </form>
                }>
                    <Show when=move || c.invite_link.get() fallback=move || view! { <p class="msg-ok"><I n="check" class="xs" />"Código "{move || c.invite_code.get()}" aceito"</p> }>
                        <p class="msg-info">"Aberto pelo link de convite · código já aplicado"</p>
                    </Show>
                    <h1>"Crie sua conta"</h1>
                    <p class="mute" style="margin:8px 0 22px">
                        {move || if c.invite_link.get() { format!("Você foi convidado(a) para o {}.", c.invite.get().map(|p| p.server_name).unwrap_or_default()) } else { "Código aceito ✓ Falta pouco.".to_string() }}
                    </p>
                    <form on:submit=step2>
                        <Show when=move || c.invite.get().is_some_and(|p| p.email.is_none()) fallback=move || view! {
                            <label class="field"><span>"E-mail"</span><input disabled prop:value=move || c.invite.get().and_then(|p| p.email).unwrap_or_default() /></label>
                        }>
                            <label class="field"><span>"E-mail"</span>
                                <input type="email" placeholder="voce@email.com" autocomplete="email" on:input=move |e| set_mail.set(event_target_value(&e)) /></label>
                        </Show>
                        <label class="field"><span>"Nome de usuário"</span>
                            <input autocapitalize="none" autocomplete="username" on:input=move |e| set_name.set(event_target_value(&e)) /></label>
                        <label class="field"><span>"Senha (mínimo 8)"</span>
                            <input type="password" autocomplete="new-password" on:input=move |e| set_pass.set(event_target_value(&e)) /></label>
                        <Show when=move || !c.err.get().is_empty()><p class="msg-err">{move || c.err.get()}</p></Show>
                        <button class="btn" type="submit">"Criar conta"</button>
                    </form>
                </Show>
            </div>
        </div>
    }
}

/// 2FA obrigatório: chave para o app autenticador (no celular o link otpauth:// abre o app direto).
#[component]
pub fn SetupMfa(c: Ctx) -> impl IntoView {
    let (code, set_code) = signal(String::new());
    let confirm = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let Some(tk) = c.ticket.get_untracked() else { return };
        spawn_local(async move {
            match api::setup_confirm(&c.base_url(), &tk, code.get_untracked().trim()).await {
                Ok(r) => signed_in(c, r),
                Err(e) => c.err.set(e),
            }
        });
    };
    view! {
        <div class="screen auth"><div class="scroll">
            <h1 style="margin-top:40px">"Ative a verificação em duas etapas"</h1>
            <p class="mute" style="margin:8px 0 18px">"Sua conta exige um app autenticador. Abra o link abaixo no celular, ou digite a chave no app, e depois digite o código de 6 dígitos."</p>
            <a class="btn alt" href=move || c.setup.get().map(|s| s.otpauth_url).unwrap_or_default()>"Abrir no app autenticador"</a>
            <div class="box" style="word-break:break-all;margin:14px 0"><small>"Chave"</small><code>{move || c.setup.get().map(|s| s.secret).unwrap_or_default()}</code></div>
            <form on:submit=confirm>
                <label class="field code"><span>"Código de 6 dígitos"</span>
                    <input inputmode="numeric" autocomplete="one-time-code" on:input=move |e| set_code.set(event_target_value(&e)) /></label>
                <Show when=move || !c.err.get().is_empty()><p class="msg-err">{move || c.err.get()}</p></Show>
                <button class="btn" type="submit">"Ativar e entrar"</button>
            </form>
        </div></div>
    }
}

#[component]
pub fn Recovery(c: Ctx) -> impl IntoView {
    view! {
        <div class="screen auth"><div class="scroll">
            <h1 style="margin-top:40px">"Códigos de recuperação"</h1>
            <p class="mute" style="margin:8px 0 18px">"Guarde em lugar seguro. Se perder o app autenticador, eles são o único jeito de entrar. Aparecem só esta vez."</p>
            <pre class="box" style="font-size:1.1em;letter-spacing:.1em">{move || c.recovery.get().join("\n")}</pre>
            <button class="btn" on:click=move |_| { c.recovery.set(vec![]); if let Some(r) = c.held.get_untracked() { c.held.set(None); signed_in(c, r) } }>"Anotei, continuar"</button>
        </div></div>
    }
}
