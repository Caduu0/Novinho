//! Conversa com o servidor por HTTP. Sempre lê o corpo como TEXTO e usa serde_json:
//! os IDs do Novinho são números de 64 bits e o JSON do navegador perderia precisão.
use gloo_net::http::Request;
use novinho_proto::*;
use serde::{de::DeserializeOwned, Serialize};

async fn call<T: DeserializeOwned>(method: &str, base: &str, path: &str, token: Option<&str>, body: Option<String>) -> Result<T, String> {
    let url = format!("{base}{path}");
    let mut b = match method {
        "GET" => Request::get(&url),
        "PUT" => Request::put(&url),
        _ => Request::post(&url),
    };
    if let Some(t) = token {
        b = b.header("Authorization", &format!("Bearer {t}"));
    }
    let req = match body {
        Some(s) => b.header("Content-Type", "application/json").body(s).map_err(|e| e.to_string())?,
        None => b.build().map_err(|e| e.to_string())?,
    };
    let resp = req.send().await.map_err(|e| format!("sem conexão: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if !(200..300).contains(&status) {
        let msg = serde_json::from_str::<ErrorResp>(&text).map(|e| e.error).unwrap_or_else(|_| format!("erro {status}"));
        return Err(msg);
    }
    // corpo vazio (204) vira "null" para tipos como ()
    let text = if text.trim().is_empty() { "null".to_string() } else { text };
    serde_json::from_str(&text).map_err(|e| format!("resposta inesperada: {e}"))
}

fn js<T: Serialize>(v: &T) -> Option<String> {
    serde_json::to_string(v).ok()
}

pub async fn login(base: &str, username: &str, password: &str, remember: bool) -> Result<AuthResp, String> {
    let r = LoginReq { username: username.into(), password: password.into(), remember, two_factor: true };
    call("POST", base, "/auth/login", None, js(&r)).await
}
pub async fn mfa_verify(base: &str, ticket: &str, code: &str) -> Result<AuthResp, String> {
    call("POST", base, "/auth/mfa/verify", None, js(&MfaCodeReq { ticket: ticket.into(), code: code.into() })).await
}
pub async fn passkey_begin(base: &str, ticket: &str) -> Result<PasskeyBegin, String> {
    call("POST", base, "/auth/passkey/begin", None, js(&MfaTicketReq { ticket: ticket.into() })).await
}
pub async fn passkey_verify(base: &str, req: &PasskeyLoginReq) -> Result<AuthResp, String> {
    call("POST", base, "/auth/passkey/verify", None, js(req)).await
}
pub async fn guilds(base: &str, t: &str) -> Result<Vec<Guild>, String> {
    call("GET", base, "/guilds", Some(t), None).await
}
pub async fn channels(base: &str, t: &str, gid: Id) -> Result<Vec<Channel>, String> {
    call("GET", base, &format!("/guilds/{gid}/channels"), Some(t), None).await
}
pub async fn messages(base: &str, t: &str, cid: Id) -> Result<Vec<Message>, String> {
    call("GET", base, &format!("/channels/{cid}/messages?limit=50"), Some(t), None).await
}
pub async fn send(base: &str, t: &str, cid: Id, content: &str) -> Result<serde_json::Value, String> {
    call("POST", base, &format!("/channels/{cid}/messages"), Some(t), js(&SendMessageReq { content: content.into(), reply_to: None })).await
}
pub async fn voice_token(base: &str, t: &str, cid: Id) -> Result<VoiceTokenResp, String> {
    call("POST", base, &format!("/channels/{cid}/voice-token"), Some(t), None).await
}
pub async fn voice_state(base: &str, t: &str, cid: Option<Id>) -> Result<serde_json::Value, String> {
    call("PUT", base, "/voice/state", Some(t), js(&VoiceStateReq { channel_id: cid, status: None })).await
}
pub async fn invite_check(base: &str, code: &str) -> Result<InvitePreview, String> {
    call("POST", base, "/auth/invite/check", None, js(&InviteCheckReq { code: code.into() })).await
}
pub async fn register(base: &str, r: &RegisterReq) -> Result<AuthResp, String> {
    call("POST", base, "/auth/register", None, js(r)).await
}
pub async fn setup_start(base: &str, ticket: &str) -> Result<MfaSetupResp, String> {
    call("POST", base, "/auth/mfa/setup/start", None, js(&MfaTicketReq { ticket: ticket.into() })).await
}
pub async fn setup_confirm(base: &str, ticket: &str, code: &str) -> Result<AuthResp, String> {
    call("POST", base, "/auth/mfa/setup/confirm", None, js(&MfaCodeReq { ticket: ticket.into(), code: code.into() })).await
}
