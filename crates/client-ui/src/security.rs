//! Verificação em duas etapas no app: a 2ª etapa do login, a janela de ativação (QR code e
//! códigos de recuperação), a página Segurança e a troca de senha obrigatória.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Mutex;
use std::thread;

use novinho_client_core::{clear_session, save_session, Api, SavedSession};
use novinho_proto::{AuthResp, MeResp, MfaSetupResp, User};
use slint::{ComponentHandle, Image, Rgb8Pixel, SharedPixelBuffer};

use crate::{Ctx, MainWindow, PasskeyRow, Security};
use novinho_proto::{PasskeyFinishReq, PasskeyLoginReq};
use slint::{ModelRc, VecModel};

use crate::webauthn::{self, Where};

/// Login parado no meio: a senha estava certa e falta a 2ª etapa.
struct Login {
    api: Api,
    ticket: String,
    remember: bool,
}

/// Ativação feita no login: já há sessão, mas o app só entra depois dos códigos guardados.
struct Signed {
    api: Api,
    user: User,
    remember: bool,
    must_change: bool,
}

/// Resultado da ativação: os códigos de recuperação e, se foi no login, a sessão nova.
type Confirmed = Result<(Vec<String>, Option<(Signed, String)>), String>;

struct Flow {
    login: Option<Login>,
    signed: Option<Signed>,
    codes: Vec<String>,
}

static FLOW: Mutex<Flow> = Mutex::new(Flow { login: None, signed: None, codes: Vec::new() });
/// Sobe quando a janela fecha ou a conta sai: respostas atrasadas são descartadas.
static SEQ: AtomicU64 = AtomicU64::new(0);

fn seq() -> u64 {
    SEQ.load(Ordering::SeqCst)
}

/// O servidor manda esta frase quando o ticket do login venceu.
fn ticket_expired(e: &str) -> bool {
    e.contains("faça o login de novo")
}

/// A chave em grupos de 4, para digitar no celular sem se perder.
fn grouped(key: &str) -> String {
    key.chars().collect::<Vec<_>>().chunks(4).map(|c| c.iter().collect::<String>()).collect::<Vec<_>>().join(" ")
}

/// Dois códigos por linha.
fn codes_text(codes: &[String]) -> String {
    codes.chunks(2).map(|pair| pair.join("     ")).collect::<Vec<_>>().join("\n")
}

/// QR code preto no branco, com a margem que os leitores pedem.
fn qr_pixels(data: &str) -> Option<SharedPixelBuffer<Rgb8Pixel>> {
    const SCALE: usize = 6;
    const QUIET: usize = 4;
    let code = qrcode::QrCode::new(data.as_bytes()).ok()?;
    let width = code.width();
    let colors = code.to_colors();
    let side = (width + 2 * QUIET) * SCALE;
    let mut buf = SharedPixelBuffer::<Rgb8Pixel>::new(side as u32, side as u32);
    for (i, px) in buf.make_mut_slice().iter_mut().enumerate() {
        let (x, y) = ((i % side) / SCALE, (i / side) / SCALE);
        let inside = (QUIET..QUIET + width).contains(&x) && (QUIET..QUIET + width).contains(&y);
        let dark = inside && colors[(y - QUIET) * width + (x - QUIET)] == qrcode::Color::Dark;
        let v = if dark { 0 } else { 255 };
        *px = Rgb8Pixel { r: v, g: v, b: v };
    }
    Some(buf)
}

/// Apaga tudo o que é segredo ou estado das janelas. Só na thread da interface.
pub(crate) fn reset_ui(w: &MainWindow) {
    SEQ.fetch_add(1, Ordering::SeqCst);
    *FLOW.lock().unwrap() = Flow { login: None, signed: None, codes: Vec::new() };
    // senão, depois de "Sair", bastaria clicar em "Entrar" de novo neste PC
    w.set_pass_text("".into());
    let s = w.global::<Security>();
    s.set_login_code(false);
    s.set_passkey_login(false);
    s.set_info("".into());
    s.set_disable_open(false);
    s.set_must_change(false);
    s.set_force_error("".into());
    s.set_loaded(false);
    s.set_enabled(false);
    s.set_required(false);
    close_wizard(&s);
    crate::devices::reset_ui(w);
}

fn close_wizard(s: &Security) {
    s.set_wizard(0);
    s.set_forced(false);
    s.set_at_login(false);
    s.set_qr(Image::default());
    s.set_key_text("".into());
    s.set_recovery_text("".into());
    s.set_copied(false);
    s.set_code("".into());
    s.set_error("".into());
    s.set_busy(false);
}

/// Resposta do login ou do cadastro (fora da thread da interface).
pub(crate) fn handle_auth(c: &Ctx, api: Api, auth: AuthResp, remember: bool) {
    if let (Some(token), Some(user)) = (auth.token.clone(), auth.user.clone()) {
        finish_login(c, Signed { api, user, remember, must_change: auth.must_change_password }, token);
        return;
    }
    let setup = auth.mfa_setup_required;
    let has_passkey = auth.passkey;
    let Some(ticket) = auth.ticket.filter(|_| auth.mfa_required || setup) else {
        c.set_error("O servidor respondeu de um jeito que este app não entende. Atualize o Novinho.");
        return;
    };
    FLOW.lock().unwrap().login = Some(Login { api, ticket, remember });
    let c2 = c.clone();
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        w.set_busy(false);
        w.set_error("".into());
        w.set_pass_text("".into());
        let s = w.global::<Security>();
        if setup {
            open_wizard(&c2, &w, true, true);
        } else {
            s.set_code("".into());
            s.set_error("".into());
            s.set_busy(false);
            s.set_use_recovery(false);
            s.set_passkey_login(has_passkey);
            s.set_login_code(true);
        }
    });
}

fn finish_login(c: &Ctx, signed: Signed, token: String) {
    if signed.remember {
        save_session(&SavedSession { server: signed.api.base.clone(), token });
    } else {
        clear_session();
    }
    let must_change = signed.must_change;
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        reset_ui(&w);
        w.global::<Security>().set_must_change(must_change);
    });
    c.enter(signed.api, signed.user);
}

/// Volta para a tela de login com um aviso. Só na thread da interface.
fn back_to_login(w: &MainWindow, msg: &str) {
    reset_ui(w);
    w.set_busy(false);
    w.set_error(msg.into());
}

/// Abre a janela de ativação e pede uma chave nova. Só na thread da interface.
fn open_wizard(c: &Ctx, w: &MainWindow, forced: bool, at_login: bool) {
    let s = w.global::<Security>();
    close_wizard(&s);
    s.set_forced(forced);
    s.set_at_login(at_login);
    s.set_wizard(1);
    request_key(c, at_login);
}

fn request_key(c: &Ctx, at_login: bool) {
    let mine = SEQ.fetch_add(1, Ordering::SeqCst) + 1;
    let source = if at_login {
        FLOW.lock().unwrap().login.as_ref().map(|l| (l.api.clone(), Some(l.ticket.clone())))
    } else {
        c.api().map(|api| (api, None))
    };
    let Some((api, ticket)) = source else { return };
    let c = c.clone();
    thread::spawn(move || {
        let r: Result<MfaSetupResp, String> = match &ticket {
            Some(t) => api.mfa_setup_start(t),
            None => api.two_factor_setup(),
        };
        let r = r.and_then(|setup| {
            let qr = qr_pixels(&setup.otpauth_url).ok_or("não consegui desenhar o QR code")?;
            Ok((qr, grouped(&setup.secret)))
        });
        let again = c.clone();
        let _ = c.ui.upgrade_in_event_loop(move |w| {
            if mine != seq() {
                return;
            }
            let s = w.global::<Security>();
            match r {
                Ok((qr, key)) => {
                    s.set_qr(Image::from_rgb8(qr));
                    s.set_key_text(key.into());
                    s.set_error("".into());
                }
                Err(e) if ticket_expired(&e) => back_to_login(&w, &e),
                Err(e) => {
                    // ativado em outro aparelho (ou resposta atrasada): reconsulta, e a janela
                    // obrigatória se fecha sozinha
                    if !at_login && e.contains("já está ativa") {
                        let c = again.clone();
                        thread::spawn(move || refresh(&c));
                    }
                    s.set_error(e.into());
                }
            }
        });
    });
}

/// Situação da conta, vinda de `GET /me`: abre ou fecha as janelas obrigatórias.
pub(crate) fn apply(c: &Ctx, me: &MeResp) {
    let (enabled, required, must_change) = (me.two_factor_enabled, me.two_factor_required, me.must_change_password);
    let c2 = c.clone();
    let generation = c.generation.load(Ordering::SeqCst);
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        if !w.get_logged_in() || generation != c2.generation.load(Ordering::SeqCst) {
            return;
        }
        let s = w.global::<Security>();
        s.set_loaded(true);
        s.set_enabled(enabled);
        s.set_required(required);
        s.set_must_change(must_change);
        if !enabled {
            s.set_disable_open(false);
        }
        let missing = required && !enabled;
        if missing && !must_change {
            if s.get_wizard() == 0 {
                open_wizard(&c2, &w, true, false);
            } else if s.get_wizard() == 1 {
                // a pessoa já tinha aberto a ativação por conta própria: agora é obrigatória
                s.set_forced(true);
            }
        } else if !missing && s.get_wizard() == 1 && s.get_forced() && !s.get_at_login() {
            // deixou de ser obrigatória (ou foi ativada em outro aparelho)
            SEQ.fetch_add(1, Ordering::SeqCst);
            close_wizard(&s);
        }
    });
}

pub(crate) fn refresh(c: &Ctx) {
    let Some(api) = c.api() else { return };
    if let Ok(me) = api.me() {
        apply(c, &me);
    }
    load_passkeys(c);
}

fn passkey_line(k: &novinho_proto::PasskeyInfo) -> String {
    let used = k.last_used.map(|t| format!("último uso {}", crate::format_date(t, "%d/%m %H:%M"))).unwrap_or_else(|| "nunca usada".into());
    format!("{} · adicionada {} · {used}", if k.kind == "phone" { "Face ID" } else { "Windows Hello" }, crate::format_date(k.created_at, "%d/%m"))
}

/// Lista as chaves de segurança na página Segurança.
pub(crate) fn load_passkeys(c: &Ctx) {
    let Some(api) = c.api() else { return };
    let Ok(list) = api.passkeys() else { return };
    let rows: Vec<PasskeyRow> = list
        .iter()
        .map(|k| PasskeyRow { id: k.id.to_string().into(), name: k.name.clone().into(), kind: k.kind.clone().into(), line: passkey_line(k).into() })
        .collect();
    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Security>().set_passkeys(ModelRc::new(VecModel::from(rows))));
}

fn passkey_msg(c: &Ctx, text: String, ok: bool, busy: bool) {
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        let s = w.global::<Security>();
        s.set_passkey_msg(text.into());
        s.set_passkey_ok(ok);
        s.set_passkey_busy(busy);
    });
}

/// Cadastra uma chave (neste PC ou no iPhone). O Windows abre a própria janela.
fn passkey_add(c: &Ctx, phone: bool) {
    let Some(w) = c.ui.upgrade() else { return };
    if w.global::<Security>().get_passkey_busy() {
        return;
    }
    if !webauthn::available() {
        passkey_msg(c, "Este Windows não tem suporte a chaves de segurança.".into(), false, false);
        return;
    }
    let Some(api) = c.api() else { return };
    passkey_msg(c, "Siga as instruções na janela do Windows…".into(), true, true);
    let c = c.clone();
    thread::spawn(move || {
        let label = if phone { "iPhone (Face ID)".to_string() } else { format!("PC {}", std::env::var("COMPUTERNAME").unwrap_or_default()).trim().to_string() };
        let r = (|| {
            let begin = api.passkey_begin()?;
            let made = webauthn::create(crate::win::main_hwnd(), &begin, &label, if phone { Where::Phone } else { Where::Pc })?;
            api.passkey_finish(&PasskeyFinishReq {
                challenge: begin.challenge.clone(),
                client_data_json: webauthn::b64(&made.client_data),
                attestation_object: webauthn::b64(&made.attestation_object),
                name: label.clone(),
                kind: if phone { "phone" } else { "pc" }.into(),
            })
        })();
        match r {
            Ok(_) => passkey_msg(&c, "Chave adicionada.".into(), true, false),
            Err(e) => passkey_msg(&c, e, false, false),
        }
        load_passkeys(&c);
    });
}

fn passkey_remove(c: &Ctx, id: String) {
    let (Some(api), Ok(id)) = (c.api(), id.parse::<i64>()) else { return };
    let c = c.clone();
    thread::spawn(move || {
        match api.passkey_remove(id) {
            Ok(()) => passkey_msg(&c, "Chave removida.".into(), true, false),
            Err(e) => passkey_msg(&c, e, false, false),
        }
        load_passkeys(&c);
    });
}

/// 2ª etapa do login com a chave de segurança.
fn login_passkey(c: &Ctx, phone: bool) {
    let Some(w) = c.ui.upgrade() else { return };
    let Some((mut api, ticket, remember)) =
        FLOW.lock().unwrap().login.as_ref().map(|l| (l.api.clone(), l.ticket.clone(), l.remember))
    else {
        back_to_login(&w, "o tempo para entrar acabou; faça o login de novo");
        return;
    };
    if !begin(&w) {
        return;
    }
    let (c, mine) = (c.clone(), seq());
    thread::spawn(move || {
        let r = (|| {
            let b = api.passkey_login_begin(&ticket)?;
            let a = webauthn::get(crate::win::main_hwnd(), &b, if phone { Where::Phone } else { Where::Pc })?;
            api.passkey_login_verify(&PasskeyLoginReq {
                ticket: ticket.clone(),
                credential_id: webauthn::b64(&a.credential_id),
                client_data_json: webauthn::b64(&a.client_data),
                authenticator_data: webauthn::b64(&a.authenticator_data),
                signature: webauthn::b64(&a.signature),
            })
        })();
        if mine != seq() {
            return;
        }
        match r {
            Ok(auth) => handle_auth(&c, api, auth, remember),
            Err(e) => show_error(&c, mine, e),
        }
    });
}

/// Marca a janela como ocupada; `false` se já havia um pedido em andamento (clique duplo).
fn begin(w: &MainWindow) -> bool {
    let s = w.global::<Security>();
    if s.get_busy() {
        return false;
    }
    s.set_busy(true);
    s.set_error("".into());
    true
}

fn show_error(c: &Ctx, mine: u64, e: String) {
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        if mine != seq() {
            return;
        }
        if ticket_expired(&e) {
            back_to_login(&w, &e);
            return;
        }
        let s = w.global::<Security>();
        s.set_busy(false);
        s.set_error(e.into());
    });
}

fn submit_login_code(c: &Ctx, code: String) {
    let Some(w) = c.ui.upgrade() else { return };
    let code = code.trim().to_string();
    if code.is_empty() {
        return;
    }
    let Some((mut api, ticket, remember)) =
        FLOW.lock().unwrap().login.as_ref().map(|l| (l.api.clone(), l.ticket.clone(), l.remember))
    else {
        back_to_login(&w, "o tempo para entrar acabou; faça o login de novo");
        return;
    };
    if !begin(&w) {
        return;
    }
    let (c, mine) = (c.clone(), seq());
    thread::spawn(move || {
        let r = api.mfa_verify(&ticket, &code);
        if mine != seq() {
            return;
        }
        match r {
            Ok(auth) => handle_auth(&c, api, auth, remember),
            Err(e) => show_error(&c, mine, e),
        }
    });
}

fn send_email_code(c: &Ctx) {
    let Some(w) = c.ui.upgrade() else { return };
    let Some((api, ticket)) = FLOW.lock().unwrap().login.as_ref().map(|l| (l.api.clone(), l.ticket.clone())) else {
        back_to_login(&w, "o tempo para entrar acabou; faça o login de novo");
        return;
    };
    if !begin(&w) {
        return;
    }
    let (c, mine) = (c.clone(), seq());
    thread::spawn(move || {
        let r = api.mfa_send_email(&ticket);
        let _ = c.ui.upgrade_in_event_loop(move |w| {
            if mine != seq() {
                return;
            }
            match r {
                Ok(()) => {
                    let s = w.global::<Security>();
                    s.set_busy(false);
                    s.set_info("Enviamos um código de 6 dígitos para o e-mail da conta. Digite-o acima.".into());
                }
                Err(e) => {
                    if ticket_expired(&e) {
                        back_to_login(&w, &e);
                    } else {
                        let s = w.global::<Security>();
                        s.set_busy(false);
                        s.set_error(e.into());
                    }
                }
            }
        });
    });
}

fn confirm(c: &Ctx, code: String) {
    let Some(w) = c.ui.upgrade() else { return };
    let code = code.trim().to_string();
    let s = w.global::<Security>();
    if code.is_empty() || s.get_key_text().is_empty() {
        return;
    }
    let at_login = s.get_at_login();
    let source = if at_login {
        FLOW.lock().unwrap().login.as_ref().map(|l| (l.api.clone(), Some((l.ticket.clone(), l.remember))))
    } else {
        c.api().map(|api| (api, None))
    };
    let Some((mut api, ticket)) = source else { return };
    if !begin(&w) {
        return;
    }
    let (c, mine) = (c.clone(), seq());
    thread::spawn(move || {
        let r: Confirmed = match ticket {
            Some((ticket, remember)) => api.mfa_setup_confirm(&ticket, &code).and_then(|auth| {
                let (Some(token), Some(user)) = (auth.token, auth.user) else {
                    return Err("o servidor não devolveu a sessão".to_string());
                };
                let signed = Signed { api, user, remember, must_change: auth.must_change_password };
                Ok((auth.recovery_codes, Some((signed, token))))
            }),
            None => api.two_factor_confirm(&code).map(|codes| (codes, None)),
        };
        match r {
            Ok((codes, signed)) => {
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    if mine != seq() {
                        return;
                    }
                    let s = w.global::<Security>();
                    s.set_busy(false);
                    s.set_code("".into());
                    s.set_error("".into());
                    s.set_recovery_text(codes_text(&codes).into());
                    s.set_qr(Image::default());
                    s.set_key_text("".into());
                    s.set_enabled(true);
                    let mut flow = FLOW.lock().unwrap();
                    flow.codes = codes;
                    if let Some((mut signed, token)) = signed {
                        signed.api.token = Some(token);
                        flow.signed = Some(signed);
                        flow.login = None;
                    }
                    drop(flow);
                    s.set_wizard(2);
                });
            }
            Err(e) => show_error(&c, mine, e),
        }
    });
}

/// "Já guardei, concluir".
fn done(c: &Ctx) {
    let Some(w) = c.ui.upgrade() else { return };
    let signed = FLOW.lock().unwrap().signed.take();
    FLOW.lock().unwrap().codes.clear();
    match signed {
        Some(signed) => {
            let token = signed.api.token.clone().unwrap_or_default();
            // a janela fica até o app entrar (sem piscar o formulário de login)
            let c = c.clone();
            thread::spawn(move || finish_login(&c, signed, token));
        }
        None => {
            close_wizard(&w.global::<Security>());
            let c = c.clone();
            thread::spawn(move || refresh(&c));
        }
    }
}

fn cancel_wizard(c: &Ctx) {
    let Some(w) = c.ui.upgrade() else { return };
    let s = w.global::<Security>();
    if s.get_at_login() {
        back_to_login(&w, "");
    } else if s.get_forced() {
        c.logout();
    } else {
        SEQ.fetch_add(1, Ordering::SeqCst);
        close_wizard(&s);
    }
}

fn copy(text: String) -> bool {
    arboard::Clipboard::new().and_then(|mut cb| cb.set_text(text)).is_ok()
}

fn disable(c: &Ctx, password: String, code: String) {
    let Some(w) = c.ui.upgrade() else { return };
    let Some(api) = c.api() else { return };
    if password.is_empty() || code.trim().is_empty() || !begin(&w) {
        return;
    }
    let (c, mine) = (c.clone(), seq());
    thread::spawn(move || match api.two_factor_disable(&password, code.trim()) {
        Ok(()) => {
            let _ = c.ui.upgrade_in_event_loop(|w| {
                let s = w.global::<Security>();
                s.set_busy(false);
                s.set_code("".into());
                s.set_disable_open(false);
                s.set_enabled(false);
            });
            c.toast(true, "Verificação em duas etapas desativada.");
        }
        Err(e) => show_error(&c, mine, e),
    });
}

fn force_change(c: &Ctx, current: String, new: String) {
    let Some(w) = c.ui.upgrade() else { return };
    let Some(api) = c.api() else { return };
    let s = w.global::<Security>();
    if s.get_busy() {
        return;
    }
    s.set_busy(true);
    s.set_force_error("".into());
    let (c, mine) = (c.clone(), seq());
    thread::spawn(move || {
        let r = api.change_password(&current, &new);
        let ok = r.is_ok();
        let _ = c.ui.upgrade_in_event_loop(move |w| {
            if mine != seq() {
                return;
            }
            let s = w.global::<Security>();
            s.set_busy(false);
            match r {
                Ok(()) => s.set_must_change(false),
                Err(e) => s.set_force_error(e.into()),
            }
        });
        if ok {
            c.toast(true, "Senha alterada.");
            // se o 2FA for obrigatório, a próxima janela abre agora
            refresh(&c);
        }
    });
}

pub(crate) fn wire(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Security>();
    let c = ctx.clone();
    s.on_submit_login_code(move |code| submit_login_code(&c, code.to_string()));
    let c = ctx.clone();
    s.on_send_email_code(move || send_email_code(&c));
    let c = ctx.clone();
    s.on_login_passkey(move |kind| login_passkey(&c, kind == 1));
    let c = ctx.clone();
    s.on_passkey_add(move |kind| passkey_add(&c, kind == 1));
    let c = ctx.clone();
    s.on_passkey_remove(move |id| passkey_remove(&c, id.to_string()));
    let ui = window.as_weak();
    s.on_cancel_login(move || {
        if let Some(w) = ui.upgrade() {
            back_to_login(&w, "");
        }
    });
    let c = ctx.clone();
    s.on_wizard_confirm(move |code| confirm(&c, code.to_string()));
    let c = ctx.clone();
    s.on_wizard_cancel(move || cancel_wizard(&c));
    let c = ctx.clone();
    s.on_wizard_done(move || done(&c));
    let c = ctx.clone();
    s.on_retry_setup(move || {
        if let Some(w) = c.ui.upgrade() {
            let s = w.global::<Security>();
            s.set_error("".into());
            request_key(&c, s.get_at_login());
        }
    });
    let ui = window.as_weak();
    s.on_copy_key(move || {
        if let Some(w) = ui.upgrade() {
            let key = w.global::<Security>().get_key_text().replace(' ', "");
            if !copy(key) {
                w.global::<Security>().set_error("Não consegui copiar. Digite a chave à mão.".into());
            }
        }
    });
    let ui = window.as_weak();
    s.on_copy_codes(move || {
        if let Some(w) = ui.upgrade() {
            let codes = FLOW.lock().unwrap().codes.join("\r\n");
            w.global::<Security>().set_copied(copy(codes));
        }
    });
    let c = ctx.clone();
    s.on_refresh(move || {
        crate::devices::refresh(&c);
        let c = c.clone();
        thread::spawn(move || refresh(&c));
    });
    let c = ctx.clone();
    s.on_start_setup(move || {
        if let Some(w) = c.ui.upgrade() {
            open_wizard(&c, &w, false, false);
        }
    });
    let c = ctx.clone();
    s.on_disable(move |password, code| disable(&c, password.to_string(), code.to_string()));
    let c = ctx.clone();
    s.on_force_change(move |current, new| force_change(&c, current.to_string(), new.to_string()));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_and_codes_are_easy_to_read() {
        assert_eq!(grouped("ABCDEFGHIJ"), "ABCD EFGH IJ");
        let codes: Vec<String> = ["a", "b", "c"].iter().map(|s| s.to_string()).collect();
        assert_eq!(codes_text(&codes), "a     b\nc");
    }

    #[test]
    fn qr_has_a_white_margin_and_dark_modules() {
        let url = "otpauth://totp/Novinho:ana?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Novinho";
        let buf = qr_pixels(url).unwrap();
        let (side, px) = (buf.width() as usize, buf.as_slice());
        assert_eq!(buf.width(), buf.height());
        assert!((0..side * 24).all(|i| px[i].r == 255), "margem de cima branca");
        // o canto do marcador de posição é escuro
        assert_eq!(px[24 * side + 24].r, 0);
    }
}
