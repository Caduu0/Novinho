//! Verificação em duas etapas (TOTP, RFC 6238), códigos de recuperação e os "resets" que só o
//! dono faz. Senhas, chaves e códigos nunca vão para log nem para o registro de auditoria.

use std::time::Duration;

use axum::{
    extract::{Path, State},
    routing::post,
    Json, Router,
};
use hmac::{Hmac, Mac};
use novinho_proto::*;
use rand::{seq::SliceRandom, Rng, RngCore};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use crate::api::{email_html, esc, find_user, password_hash_of, perms_of};
use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::{self, Auth};
use crate::notify::Kind;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/auth/mfa/verify", post(verify_login))
        .route("/auth/mfa/email", post(send_email_code))
        .route("/auth/mfa/setup/start", post(ticket_setup_start))
        .route("/auth/mfa/setup/confirm", post(ticket_setup_confirm))
        .route("/me/2fa/setup", post(my_setup))
        .route("/me/2fa/confirm", post(my_confirm))
        .route("/me/2fa/disable", post(my_disable))
        .route("/admin/users/{username}/reset-password", post(admin_reset_password))
        .route("/admin/users/{username}/reset-2fa", post(admin_reset_2fa))
}

// ---------- TOTP e códigos (sem banco) ----------

const STEP_SECS: i64 = 30;
const DIGITS: u32 = 6;
const RECOVERY_COUNT: usize = 8;
const RECOVERY_LEN: usize = 10;
/// Sem 0/o, 1/l/i: o código é copiado à mão.
const RECOVERY_CHARS: &[u8] = b"abcdefghjkmnpqrstuvwxyz23456789";
const TICKET_MS: i64 = 10 * 60 * 1000;
/// Menor que o prazo de resposta do app (15 s).
pub(crate) const MAIL_TIMEOUT: Duration = Duration::from_secs(12);

fn hotp(secret: &[u8], counter: u64, digits: u32) -> u32 {
    let mut mac = Hmac::<Sha1>::new_from_slice(secret).expect("HMAC aceita chave de qualquer tamanho");
    mac.update(&counter.to_be_bytes());
    let h = mac.finalize().into_bytes();
    let off = (h[19] & 0x0f) as usize;
    let bin = u32::from_be_bytes([h[off] & 0x7f, h[off + 1], h[off + 2], h[off + 3]]);
    bin % 10u32.pow(digits)
}

/// Passo (janela de 30 s) em que `code` vale: o atual, o anterior ou o seguinte. Passos já usados
/// (`<= last_step`) não valem de novo.
fn matching_step(secret: &[u8], code: &str, now_secs: i64, last_step: i64) -> Option<i64> {
    if code.len() != DIGITS as usize || !code.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let wanted: u32 = code.parse().ok()?;
    let current = now_secs / STEP_SECS;
    (current - 1..=current + 1).find(|&s| s > last_step && s >= 0 && hotp(secret, s as u64, DIGITS) == wanted)
}

fn base32(data: &[u8]) -> String {
    const ABC: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let (mut out, mut buf, mut bits) = (String::new(), 0u32, 0u32);
    for &b in data {
        buf = ((buf << 8) | b as u32) & 0x1fff;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ABC[((buf >> bits) & 31) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ABC[((buf << (5 - bits)) & 31) as usize] as char);
    }
    out
}

fn new_secret() -> Vec<u8> {
    let mut b = vec![0u8; 20];
    rand::thread_rng().fill_bytes(&mut b);
    b
}

fn otpauth_url(username: &str, secret_b32: &str) -> String {
    let label: String = username
        .bytes()
        .map(|b| match b {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'.' | b'_' | b'-' => (b as char).to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect();
    format!("otpauth://totp/Novinho:{label}?secret={secret_b32}&issuer=Novinho&algorithm=SHA1&digits=6&period=30")
}

fn setup_resp(username: &str, secret: &[u8]) -> MfaSetupResp {
    let secret = base32(secret);
    MfaSetupResp { otpauth_url: otpauth_url(username, &secret), secret }
}

/// 8 códigos no formato `abcde-fgh23`.
fn new_recovery_codes() -> Vec<String> {
    let mut rng = rand::thread_rng();
    (0..RECOVERY_COUNT)
        .map(|_| {
            let raw: String =
                (0..RECOVERY_LEN).map(|_| *RECOVERY_CHARS.choose(&mut rng).expect("lista não vazia") as char).collect();
            format!("{}-{}", &raw[..5], &raw[5..])
        })
        .collect()
}

/// Aceita maiúsculas, espaços e a falta do hífen. `None`: não tem cara de código de recuperação.
fn normalize_recovery(code: &str) -> Option<String> {
    let t: String = code.chars().filter(|c| !c.is_whitespace() && *c != '-').collect::<String>().to_ascii_lowercase();
    (t.len() == RECOVERY_LEN && t.bytes().all(|b| RECOVERY_CHARS.contains(&b))).then_some(t)
}

fn recovery_hash(normalized: &str) -> Vec<u8> {
    Sha256::digest(normalized.as_bytes()).to_vec()
}

fn hashes_of(codes: &[String]) -> Vec<Vec<u8>> {
    codes.iter().filter_map(|c| normalize_recovery(c)).map(|c| recovery_hash(&c)).collect()
}

/// Senha temporária de 16 caracteres, com maiúscula, minúscula e número, sem os que se confundem
/// (0 O o, 1 l I). `thread_rng` é um gerador criptográfico.
fn temporary_password() -> String {
    const UPPER: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZ";
    const LOWER: &[u8] = b"abcdefghijkmnpqrstuvwxyz";
    const NUMBER: &[u8] = b"23456789";
    let all = [UPPER, LOWER, NUMBER].concat();
    let mut rng = rand::thread_rng();
    let mut out: Vec<u8> = [UPPER, LOWER, NUMBER].iter().map(|set| set[rng.gen_range(0..set.len())]).collect();
    while out.len() < 16 {
        out.push(all[rng.gen_range(0..all.len())]);
    }
    out.shuffle(&mut rng);
    out.into_iter().map(char::from).collect()
}

// ---------- situação da conta ----------

/// Donos são sempre obrigados; os demais, se algum cargo deles pedir.
pub async fn required(st: &AppState, u: &User) -> AppResult<bool> {
    Ok(u.role == Role::Owner || perms_of(st, u).await?.contains(&Perm::RequireTwoFactor))
}

/// (2FA ativo, precisa trocar a senha)
pub async fn flags(st: &AppState, id: Id) -> AppResult<(bool, bool)> {
    Ok(sqlx::query_as("SELECT totp_enabled, must_change_password FROM users WHERE id = $1")
        .bind(id)
        .fetch_one(&st.db)
        .await?)
}

/// Cria a sessão e registra a entrada.
pub(crate) async fn sign_in(st: &AppState, user: User, remember: bool, detail: &str, ip: &str) -> AppResult<AuthResp> {
    let (_, must_change_password) = flags(st, user.id).await?;
    let token = auth::create_session(st, user.id, remember).await?;
    audit::record(st, Some(&user), "login_ok", &user.username, detail).await;
    crate::notify::new_place(st, user.id, ip).await;
    Ok(AuthResp { token: Some(token), user: Some(user), must_change_password, ..Default::default() })
}

/// Depois da senha certa (login ou cadastro): entra direto, ou devolve um ticket para a 2ª etapa.
/// Conta com 2FA nunca recebe sessão por aqui, qualquer que seja o app.
pub async fn after_password(st: &AppState, user: User, remember: bool, app_supports: bool, ip: &str) -> AppResult<AuthResp> {
    let (totp, _) = flags(st, user.id).await?;
    // chave de segurança cadastrada vale como 2ª etapa, como o app de códigos
    let keys = crate::passkey::count(st, user.id).await? > 0;
    let enabled = totp || keys;
    if !enabled && !required(st, &user).await? {
        return sign_in(st, user, remember, "", ip).await;
    }
    if !app_supports {
        return Err(AppError::Conflict(
            "esta conta usa verificação em duas etapas: atualize o Novinho para entrar",
        ));
    }
    let ticket = auth::new_token();
    let now = now_ms();
    sqlx::query("DELETE FROM mfa_tickets WHERE expires_at <= $1").bind(now).execute(&st.db).await?;
    sqlx::query("INSERT INTO mfa_tickets (token_hash, user_id, kind, remember, expires_at) VALUES ($1,$2,$3,$4,$5)")
        .bind(auth::token_hash(&ticket))
        .bind(user.id)
        .bind(if enabled { "verify" } else { "setup" })
        .bind(remember)
        .bind(now + TICKET_MS)
        .execute(&st.db)
        .await?;
    Ok(AuthResp { mfa_required: enabled, mfa_setup_required: !enabled, ticket: Some(ticket), passkey: keys, ..Default::default() })
}

const TICKET_GONE: &str = "o tempo para entrar acabou; faça o login de novo";

/// Quem é o dono do ticket (sem gastá-lo).
pub(crate) async fn ticket_user(st: &AppState, ticket: &str, kind: &str) -> AppResult<(User, bool)> {
    let r: Option<(i64, String, String, String, bool, bool)> = sqlx::query_as(
        "SELECT u.id, u.username, u.display_name, u.role, u.disabled, t.remember FROM mfa_tickets t \
         JOIN users u ON u.id = t.user_id WHERE t.token_hash = $1 AND t.kind = $2 AND t.expires_at > $3",
    )
    .bind(auth::token_hash(ticket))
    .bind(kind)
    .bind(now_ms())
    .fetch_optional(&st.db)
    .await?;
    let Some((id, username, display_name, role, disabled, remember)) = r else {
        return Err(AppError::BadRequest(TICKET_GONE));
    };
    if disabled {
        return Err(AppError::Conflict("conta desativada, fale com um administrador"));
    }
    Ok((User { id, username, display_name, role: Role::parse(&role), avatar: None }, remember))
}

/// Gasta o ticket: só um pedido consegue.
pub(crate) async fn spend_ticket(st: &AppState, ticket: &str) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM mfa_tickets WHERE token_hash = $1")
        .bind(auth::token_hash(ticket))
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 1 {
        Ok(())
    } else {
        Err(AppError::BadRequest(TICKET_GONE))
    }
}

/// Conta a tentativa antes de conferir (trava contra adivinhar o código).
pub(crate) fn count_attempt(st: &AppState, user: Id) -> AppResult<()> {
    if st.logins.key_attempt(&guard_key(user), now_ms()) {
        Ok(())
    } else {
        Err(AppError::TooMany("muitas tentativas erradas; espere alguns minutos"))
    }
}

/// O ':' não é aceito em nome de usuário: não colide com a trava de senha.
pub(crate) fn guard_key(user: Id) -> String {
    format!("mfa:{user}")
}

const WRONG_CODE: &str = "código incorreto ou já usado";

#[derive(PartialEq, Eq)]
enum Factor {
    App,
    Recovery,
    Email,
}

/// Quanto tempo vale o código enviado por e-mail.
const EMAIL_CODE_MS: i64 = 10 * 60 * 1000;
/// Intervalo mínimo entre dois envios para o mesmo login.
const EMAIL_RESEND_MS: i64 = 45 * 1000;

fn email_code() -> String {
    format!("{:06}", rand::thread_rng().gen_range(0..1_000_000u32))
}

/// Confere o código enviado por e-mail e o gasta (só um pedido consegue).
async fn use_email_code(st: &AppState, ticket: &str, code: &str) -> AppResult<bool> {
    let compact: String = code.chars().filter(|c| c.is_ascii_digit()).collect();
    if compact.len() != 6 {
        return Ok(false);
    }
    let r = sqlx::query(
        "UPDATE mfa_tickets SET email_code_hash = NULL WHERE token_hash = $1 AND email_code_hash = $2 AND email_code_expires > $3",
    )
    .bind(auth::token_hash(ticket))
    .bind(recovery_hash(&compact))
    .bind(now_ms())
    .execute(&st.db)
    .await?;
    Ok(r.rows_affected() == 1)
}

/// E-mail do código: logo, título com a palavra em destaque, o código num quadro e o aviso de validade.
pub(crate) fn email_code_html(base: &str, code: &str) -> String {
    format!(
        "<!doctype html><html lang=\"pt-BR\"><body style=\"margin:0;padding:24px 12px;background:#f2f3f5;\
         font-family:Segoe UI,Arial,sans-serif;color:#2e3338\">\
         <table role=\"presentation\" width=\"100%\" cellpadding=\"0\" cellspacing=\"0\"><tr><td align=\"center\">\
         <table role=\"presentation\" width=\"480\" cellpadding=\"0\" cellspacing=\"0\" style=\"max-width:480px;width:100%;\
         background:#ffffff;border-radius:10px;overflow:hidden\">\
         <tr><td align=\"center\" style=\"padding:28px 28px 0\"><img src=\"{base}/logo.png\" width=\"56\" height=\"56\" alt=\"Novinho\" \
         style=\"display:block;border-radius:14px\"></td></tr>\
         <tr><td align=\"center\" style=\"padding:18px 28px 0\">\
         <p style=\"margin:0 0 6px;font-size:12px;letter-spacing:2px;text-transform:uppercase;color:#80848e\">Verificação em duas etapas</p>\
         <h1 style=\"margin:0;font-size:26px;line-height:1.25;color:#1e1f22\">Seu <span style=\"color:#d99a00\">código</span> de acesso</h1>\
         <p style=\"margin:12px 0 0;font-size:15px;line-height:1.5;color:#4e5058\">Digite este código no Novinho para concluir a entrada na sua conta.</p>\
         </td></tr>\
         <tr><td align=\"center\" style=\"padding:24px 28px\">\
         <div style=\"display:inline-block;background:#FFF4D1;border:2px solid #FFC21A;border-radius:12px;padding:16px 28px;\
         font-family:Consolas,Menlo,monospace;font-size:38px;font-weight:700;letter-spacing:10px;color:#1e1f22\">{code}</div>\
         <p style=\"margin:16px 0 0;font-size:13px;line-height:1.5;color:#6d6f78\">Vale por <b>10 minutos</b> e só pode ser usado <b>uma vez</b>.</p>\
         </td></tr>\
         <tr><td style=\"padding:0 28px 24px\"><p style=\"margin:0;font-size:13px;line-height:1.5;color:#6d6f78;text-align:center\">\
         Se você não tentou entrar, ignore este e-mail e não passe o código a ninguém: quem pede o código não é do Novinho.</p></td></tr>\
         <tr><td align=\"center\" style=\"background:#1e1f22;padding:16px 28px;font-size:12px;color:#949ba4\">Novinho · mensagem automática, não responda.</td></tr>\
         </table></td></tr></table></body></html>"
    )
}

/// Manda um código de 6 dígitos para o e-mail da conta, no meio do login (para quem está sem o celular).
async fn send_email_code(State(st): State<AppState>, Json(req): Json<MfaTicketReq>) -> AppResult<Json<Health>> {
    let (user, _) = ticket_user(&st, &req.ticket, "verify").await?;
    let Some(mailer) = st.mailer.clone() else {
        return Err(AppError::Conflict("este servidor não envia e-mails"));
    };
    let row: Option<(Option<String>,)> = sqlx::query_as("SELECT email FROM users WHERE id = $1").bind(user.id).fetch_optional(&st.db).await?;
    let Some((Some(email),)) = row else {
        return Err(AppError::Conflict("esta conta não tem e-mail cadastrado"));
    };
    let now = now_ms();
    let hash = auth::token_hash(&req.ticket);
    let (last,): (i64,) = sqlx::query_as("SELECT email_code_expires FROM mfa_tickets WHERE token_hash = $1")
        .bind(&hash)
        .fetch_one(&st.db)
        .await?;
    if last > 0 && now < last - EMAIL_CODE_MS + EMAIL_RESEND_MS {
        return Err(AppError::TooMany("espere alguns segundos para pedir outro código"));
    }
    let code = email_code();
    sqlx::query("UPDATE mfa_tickets SET email_code_hash = $2, email_code_expires = $3 WHERE token_hash = $1")
        .bind(&hash)
        .bind(recovery_hash(&code))
        .bind(now + EMAIL_CODE_MS)
        .execute(&st.db)
        .await?;
    let text = format!("Seu código de acesso do Novinho: {code}\n\nVale por 10 minutos e só pode ser usado uma vez. Se você não tentou entrar, ignore este e-mail.");
    let html = email_code_html(&st.public_url, &code);
    let sent = tokio::time::timeout(MAIL_TIMEOUT, mailer.send_html(&email, &format!("{code} é o seu código do Novinho"), text, html)).await;
    match sent {
        Ok(Ok(())) => Ok(Json(ok())),
        _ => Err(AppError::Conflict("não consegui enviar o e-mail agora; tente de novo")),
    }
}

/// Confere um código do celular ou de recuperação e já o marca como usado.
async fn use_second_factor(st: &AppState, user: Id, code: &str) -> AppResult<Option<Factor>> {
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let row: (Option<Vec<u8>>, i64, bool) =
        sqlx::query_as("SELECT totp_secret, totp_last_step, totp_enabled FROM users WHERE id = $1")
            .bind(user)
            .fetch_one(&st.db)
            .await?;
    let (Some(secret), last_step, true) = row else { return Ok(None) };
    if let Some(step) = matching_step(&secret, &compact, now_ms() / 1000, last_step) {
        // a condição no UPDATE impede que dois pedidos usem o mesmo código
        let r = sqlx::query("UPDATE users SET totp_last_step = $2 WHERE id = $1 AND totp_last_step < $2")
            .bind(user)
            .bind(step)
            .execute(&st.db)
            .await?;
        return Ok((r.rows_affected() == 1).then_some(Factor::App));
    }
    let Some(normalized) = normalize_recovery(code) else { return Ok(None) };
    let r = sqlx::query(
        "UPDATE users SET recovery_hashes = array_remove(recovery_hashes, $2) WHERE id = $1 AND $2 = ANY(recovery_hashes)",
    )
    .bind(user)
    .bind(recovery_hash(&normalized))
    .execute(&st.db)
    .await?;
    Ok((r.rows_affected() == 1).then_some(Factor::Recovery))
}

async fn verify_login(
    State(st): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(req): Json<MfaCodeReq>,
) -> AppResult<Json<AuthResp>> {
    let ip = crate::api::client_ip(&headers, peer);
    let (user, remember) = ticket_user(&st, &req.ticket, "verify").await?;
    count_attempt(&st, user.id)?;
    let by_mail = use_email_code(&st, &req.ticket, &req.code).await?;
    let factor = if by_mail { Some(Factor::Email) } else { use_second_factor(&st, user.id, &req.code).await? };
    let Some(factor) = factor else {
        audit::record(&st, None, "login_fail", &user.username, "código da 2ª etapa incorreto").await;
        return Err(AppError::BadRequest(WRONG_CODE));
    };
    spend_ticket(&st, &req.ticket).await?;
    st.logins.key_succeeded(&guard_key(user.id));
    let detail = if factor == Factor::Email {
        "com código enviado por e-mail"
    } else if factor == Factor::Recovery {
        crate::notify::account(&st, user.id, Kind::Security, "Um código de recuperação foi usado",
            "Alguém entrou na sua conta com um código de recuperação. Se não foi você, troque a senha e fale com um administrador.").await;
        let left: Option<(Option<i32>,)> =
            sqlx::query_as("SELECT array_length(recovery_hashes, 1) FROM users WHERE id = $1").bind(user.id).fetch_optional(&st.db).await.ok().flatten();
        let left = left.and_then(|(n,)| n).unwrap_or(0);
        if left <= 2 {
            crate::notify::account(&st, user.id, Kind::Info, "Seus códigos de recuperação estão acabando",
                &format!("Restam {left} códigos de recuperação da verificação em duas etapas. Desative e ative de novo para gerar códigos novos.")).await;
        }
        "com código de recuperação"
    } else {
        "com verificação em duas etapas"
    };
    Ok(Json(sign_in(&st, user, remember, detail, &ip).await?))
}

// ---------- ativar e desativar ----------

/// Guarda uma chave nova (ainda desligada). Com o 2FA já ativo, não troca nada.
async fn start_setup(st: &AppState, u: &User) -> AppResult<MfaSetupResp> {
    let secret = new_secret();
    let r = sqlx::query("UPDATE users SET totp_secret = $2 WHERE id = $1 AND NOT totp_enabled")
        .bind(u.id)
        .bind(&secret)
        .execute(&st.db)
        .await?;
    if r.rows_affected() != 1 {
        return Err(AppError::Conflict("a verificação em duas etapas já está ativa"));
    }
    Ok(setup_resp(&u.username, &secret))
}

/// Liga o 2FA se o código bater com a chave pendente. Devolve os códigos de recuperação, que só
/// aparecem esta vez (no banco fica o hash).
async fn confirm_setup(st: &AppState, u: &User, code: &str) -> AppResult<Vec<String>> {
    count_attempt(st, u.id)?;
    let row: (Option<Vec<u8>>, bool) = sqlx::query_as("SELECT totp_secret, totp_enabled FROM users WHERE id = $1")
        .bind(u.id)
        .fetch_one(&st.db)
        .await?;
    let secret = match row {
        (_, true) => return Err(AppError::Conflict("a verificação em duas etapas já está ativa")),
        (None, _) => return Err(AppError::BadRequest("comece a ativação de novo")),
        (Some(s), _) => s,
    };
    let compact: String = code.chars().filter(|c| !c.is_whitespace()).collect();
    let Some(step) = matching_step(&secret, &compact, now_ms() / 1000, 0) else {
        return Err(AppError::BadRequest("código incorreto: confira a hora do celular e tente o código atual"));
    };
    let codes = new_recovery_codes();
    let r = sqlx::query(
        "UPDATE users SET totp_enabled = TRUE, totp_last_step = $2, recovery_hashes = $3 \
         WHERE id = $1 AND NOT totp_enabled AND totp_secret = $4",
    )
    .bind(u.id)
    .bind(step)
    .bind(hashes_of(&codes))
    .bind(&secret)
    .execute(&st.db)
    .await?;
    if r.rows_affected() != 1 {
        return Err(AppError::BadRequest("comece a ativação de novo"));
    }
    st.logins.key_succeeded(&guard_key(u.id));
    audit::record(st, Some(u), "two_factor_enable", &u.username, "").await;
    crate::notify::account(st, u.id, Kind::Security, "Verificação em duas etapas ativada",
        "A sua conta passou a pedir um código do celular no login. Se não foi você, fale com um administrador agora.").await;
    Ok(codes)
}

async fn ticket_setup_start(State(st): State<AppState>, Json(req): Json<MfaTicketReq>) -> AppResult<Json<MfaSetupResp>> {
    let (user, _) = ticket_user(&st, &req.ticket, "setup").await?;
    Ok(Json(start_setup(&st, &user).await?))
}

async fn ticket_setup_confirm(
    State(st): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    Json(req): Json<MfaCodeReq>,
) -> AppResult<Json<AuthResp>> {
    let ip = crate::api::client_ip(&headers, peer);
    let (user, remember) = ticket_user(&st, &req.ticket, "setup").await?;
    let codes = confirm_setup(&st, &user, &req.code).await?;
    spend_ticket(&st, &req.ticket).await?;
    let mut resp = sign_in(&st, user, remember, "ativou a verificação em duas etapas", &ip).await?;
    resp.recovery_codes = codes;
    Ok(Json(resp))
}

async fn my_setup(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<MfaSetupResp>> {
    Ok(Json(start_setup(&st, &u).await?))
}

async fn my_confirm(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<CodeReq>,
) -> AppResult<Json<RecoveryCodesResp>> {
    Ok(Json(RecoveryCodesResp { recovery_codes: confirm_setup(&st, &u, &req.code).await? }))
}

async fn my_disable(
    State(st): State<AppState>,
    Auth(u): Auth,
    Json(req): Json<DisableTwoFactorReq>,
) -> AppResult<Json<Health>> {
    if required(&st, &u).await? {
        return Err(AppError::BadRequest("o seu cargo exige a verificação em duas etapas; não dá para desativar"));
    }
    if !flags(&st, u.id).await?.0 {
        return Err(AppError::Conflict("a verificação em duas etapas já está desativada"));
    }
    count_attempt(&st, u.id)?;
    if !auth::verify_password(req.password, password_hash_of(&st, u.id).await?).await {
        return Err(AppError::BadRequest("a senha está incorreta"));
    }
    if use_second_factor(&st, u.id, &req.code).await?.is_none() {
        return Err(AppError::BadRequest(WRONG_CODE));
    }
    clear_two_factor(&st, u.id).await?;
    st.logins.key_succeeded(&guard_key(u.id));
    audit::record(&st, Some(&u), "two_factor_disable", &u.username, "").await;
    crate::notify::account(&st, u.id, Kind::Security, "Verificação em duas etapas desativada",
        "A sua conta voltou a pedir só a senha. Se não foi você, troque a senha e fale com um administrador agora.").await;
    Ok(Json(ok()))
}

async fn clear_two_factor(st: &AppState, id: Id) -> AppResult<()> {
    sqlx::query(
        "UPDATE users SET totp_secret = NULL, totp_enabled = FALSE, totp_last_step = 0, recovery_hashes = '{}' \
         WHERE id = $1",
    )
    .bind(id)
    .execute(&st.db)
    .await?;
    // o reset de 2FA do dono também solta as chaves de segurança (quem perdeu o aparelho volta a entrar)
    sqlx::query("DELETE FROM passkeys WHERE user_id = $1").bind(id).execute(&st.db).await?;
    Ok(())
}

fn ok() -> Health {
    Health { status: "ok".into(), version: String::new() }
}

// ---------- resets feitos pelo dono ----------

/// A conta alvo, só se quem pede é dono e não é a própria conta.
async fn owner_target(st: &AppState, actor: &User, username: &str) -> AppResult<User> {
    if actor.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    let target = find_user(st, username).await?;
    let supreme = crate::api::supreme_id(st).await?;
    if target.id == actor.id {
        // só o Dono supremo usa estas ações na própria conta (ninguém está acima dele para fazer por ele)
        if actor.id == supreme {
            return Ok(target);
        }
        return Err(AppError::BadRequest("para a sua própria conta, use Configurações > Segurança"));
    }
    if target.id == supreme {
        return Err(AppError::Forbidden); // ninguém mais mexe na conta do Dono supremo
    }
    // o cargo Dono pode ser movido na lista: resetar também exige estar acima da pessoa
    if !crate::api::can_act_on(st, actor, &target).await? {
        return Err(AppError::Forbidden);
    }
    Ok(target)
}

async fn end_sessions(st: &AppState, id: Id) -> AppResult<()> {
    sqlx::query("DELETE FROM sessions WHERE user_id = $1").bind(id).execute(&st.db).await?;
    sqlx::query("DELETE FROM mfa_tickets WHERE user_id = $1").bind(id).execute(&st.db).await?;
    st.kick_user(id);
    Ok(())
}

/// Gera uma senha temporária e manda por e-mail. Se o e-mail não sair, a senha antiga continua.
async fn admin_reset_password(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
) -> AppResult<Json<Health>> {
    let target = owner_target(&st, &u, &username).await?;
    let Some(mailer) = st.mailer.clone() else {
        return Err(AppError::Unavailable("e-mail não configurado neste servidor: a senha não foi alterada"));
    };
    let (email,): (Option<String>,) =
        sqlx::query_as("SELECT email FROM users WHERE id = $1").bind(target.id).fetch_one(&st.db).await?;
    let Some(email) = email.filter(|e| !e.trim().is_empty()) else {
        return Err(AppError::BadRequest("usuário sem e-mail cadastrado: a senha não foi alterada"));
    };

    let password = temporary_password();
    let hash = auth::hash_password(password.clone()).await?;
    let note = "Ao entrar com ela, o Novinho vai pedir para você criar uma senha nova. \
                Se você não esperava este e-mail, fale com um dono do servidor.";
    let text = format!(
        "Olá, {}!\n\nUm dono do Novinho redefiniu a sua senha.\nSua senha temporária é:\n\n{password}\n\n{note}",
        target.username
    );
    let html = email_html(
        &st.public_url,
        &format!("Nova senha de {}", esc(&target.username)),
        &format!(
            "Um dono do Novinho redefiniu a sua senha. Sua senha temporária é:<br>\
             <b style=\"font-family:Consolas,monospace;font-size:20px;color:#1e1f22\">{password}</b>"
        ),
        "Abrir o Novinho",
        &format!("{}/download", st.public_url),
        note,
    );
    let sent = tokio::time::timeout(MAIL_TIMEOUT, mailer.send_html(&email, "Sua nova senha do Novinho", text, html)).await;
    let failure = match sent {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e),
        Err(_) => Some("o servidor de e-mail demorou demais".to_string()),
    };
    if let Some(e) = failure {
        eprintln!("falha ao enviar senha temporária por e-mail: {e}");
        return Err(AppError::Unavailable("não foi possível enviar o e-mail: a senha não foi alterada"));
    }

    let mut tx = st.db.begin().await?;
    sqlx::query("UPDATE users SET password_hash = $2, must_change_password = TRUE WHERE id = $1")
        .bind(target.id)
        .bind(hash)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM password_resets WHERE user_id = $1").bind(target.id).execute(&mut *tx).await?;
    tx.commit().await?;
    end_sessions(&st, target.id).await?;
    audit::record(&st, Some(&u), "password_admin_reset", &target.username, "senha temporária enviada por e-mail").await;
    Ok(Json(ok()))
}

/// Desliga o 2FA de quem perdeu o celular. Se o cargo exigir, a pessoa ativa de novo ao entrar.
async fn admin_reset_2fa(
    State(st): State<AppState>,
    Auth(u): Auth,
    Path(username): Path<String>,
) -> AppResult<Json<Health>> {
    let target = owner_target(&st, &u, &username).await?;
    clear_two_factor(&st, target.id).await?;
    end_sessions(&st, target.id).await?;
    audit::record(&st, Some(&u), "two_factor_admin_reset", &target.username, "").await;
    crate::notify::account(&st, target.id, Kind::Security, "Sua verificação em duas etapas foi redefinida",
        "Um dono do Novinho desligou a verificação em duas etapas da sua conta. Se você não pediu isso, fale com um dono agora.").await;
    Ok(Json(ok()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Apêndice B do RFC 6238 (SHA1, 8 dígitos).
    const RFC_SECRET: &[u8] = b"12345678901234567890";

    #[test]
    fn email_code_is_six_digits_and_shown_in_the_mail() {
        for _ in 0..50 {
            let c = email_code();
            assert_eq!(c.len(), 6);
            assert!(c.chars().all(|d| d.is_ascii_digit()));
        }
        let html = email_code_html("https://x", "012345");
        assert!(html.contains("012345") && html.contains("10 minutos") && html.contains("uma vez"));
    }

    #[test]
    fn rfc_6238_vectors() {
        for (time, code) in [
            (59i64, 94_287_082),
            (1_111_111_109, 7_081_804),
            (1_111_111_111, 14_050_471),
            (1_234_567_890, 89_005_924),
            (2_000_000_000, 69_279_037),
            (20_000_000_000, 65_353_130),
        ] {
            assert_eq!(hotp(RFC_SECRET, (time / 30) as u64, 8), code, "t={time}");
        }
    }

    #[test]
    fn six_digit_code_accepts_one_step_of_clock_drift() {
        // os 6 últimos dígitos do vetor de t=59 (passo 1)
        assert_eq!(matching_step(RFC_SECRET, "287082", 59, 0), Some(1));
        assert_eq!(matching_step(RFC_SECRET, "287082", 89, 0), Some(1), "passo anterior");
        assert_eq!(matching_step(RFC_SECRET, "287082", 29, 0), Some(1), "passo seguinte");
        assert_eq!(matching_step(RFC_SECRET, "287082", 120, 0), None, "dois passos já não vale");
        assert_eq!(matching_step(RFC_SECRET, "081804", 1_111_111_109, 0), Some(37_037_036), "zero à esquerda");
    }

    #[test]
    fn a_code_cannot_be_used_twice() {
        let step = matching_step(RFC_SECRET, "287082", 59, 0).unwrap();
        assert_eq!(matching_step(RFC_SECRET, "287082", 59, step), None);
    }

    #[test]
    fn malformed_codes_are_refused() {
        for bad in ["", "28708", "2870820", "28708a", "+87082", "94287082"] {
            assert_eq!(matching_step(RFC_SECRET, bad, 59, 0), None, "{bad:?}");
        }
    }

    #[test]
    fn base32_matches_rfc_4648() {
        for (plain, enc) in [("", ""), ("f", "MY"), ("fo", "MZXQ"), ("foo", "MZXW6"), ("foobar", "MZXW6YTBOI")] {
            assert_eq!(base32(plain.as_bytes()), enc);
        }
        assert_eq!(base32(RFC_SECRET), "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(base32(&new_secret()).len(), 32);
    }

    #[test]
    fn otpauth_url_escapes_the_name() {
        let u = otpauth_url("joão", "ABC");
        assert!(u.starts_with("otpauth://totp/Novinho:jo%C3%A3o?secret=ABC&issuer=Novinho"), "{u}");
    }

    #[test]
    fn recovery_codes_are_eight_different_and_readable() {
        let codes = new_recovery_codes();
        assert_eq!(codes.len(), 8);
        assert_eq!(codes.iter().collect::<std::collections::HashSet<_>>().len(), 8);
        for c in &codes {
            assert_eq!(c.len(), 11);
            assert_eq!(&c[5..6], "-");
            assert!(!c.contains(['0', 'o', '1', 'l', 'i']), "{c}");
            assert!(normalize_recovery(c).is_some());
        }
        let hashes = hashes_of(&codes);
        assert_eq!(hashes.len(), 8);
        assert!(hashes.iter().all(|h| h.len() == 32), "no banco vai só o hash");
    }

    #[test]
    fn recovery_code_is_forgiving_about_typing() {
        let a = normalize_recovery("abcde-fgh23").unwrap();
        assert_eq!(normalize_recovery(" ABCDE FGH23 "), Some(a.clone()));
        assert_eq!(normalize_recovery("abcdefgh23"), Some(a));
        assert_eq!(normalize_recovery("123456"), None, "código do celular não é de recuperação");
        assert_eq!(normalize_recovery("abcde-fgh2"), None);
    }

    #[test]
    fn temporary_password_is_long_mixed_and_unambiguous() {
        let mut seen = std::collections::HashSet::new();
        for _ in 0..500 {
            let p = temporary_password();
            assert_eq!(p.chars().count(), 16);
            assert!(p.chars().all(|c| c.is_ascii_alphanumeric()), "{p}");
            assert!(!p.contains(['0', 'O', 'o', '1', 'l', 'I']), "{p}");
            assert!(p.chars().any(|c| c.is_ascii_uppercase()));
            assert!(p.chars().any(|c| c.is_ascii_lowercase()));
            assert!(p.chars().any(|c| c.is_ascii_digit()));
            assert!(seen.insert(p), "repetiu");
        }
    }
}
