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
        "PATCH" => Request::patch(&url),
        "DELETE" => Request::delete(&url),
        _ => Request::post(&url),
    };
    if let Some(t) = token {
        b = b.header("Authorization", &format!("Bearer {t}"));
    }
    // o servidor guarda por onde a sessão entra (aparece em Dispositivos conectados e na Atividade do painel)
    b = b.header(DEVICE_HEADER, match crate::call::platform().as_str() { "mobile" => WEB_DEVICE_MOBILE, "pc" => WEB_DEVICE_PC, _ => WEB_DEVICE });
    let req = match body {
        Some(s) => b.header("Content-Type", "application/json").body(s).map_err(|e| e.to_string())?,
        None => b.build().map_err(|e| e.to_string())?,
    };
    let resp = req.send().await.map_err(|e| format!("sem conexão: {e}"))?;
    let status = resp.status();
    let text = resp.text().await.map_err(|e| e.to_string())?;
    if status == 401 && token.is_some() {
        return Err(SESSION_GONE.to_string());
    }
    if !(200..300).contains(&status) {
        let msg = serde_json::from_str::<ErrorResp>(&text).map(|e| e.error).unwrap_or_else(|_| format!("erro {status}"));
        return Err(msg);
    }
    // corpo vazio (204) vira "null" para tipos como ()
    let text = if text.trim().is_empty() { "null".to_string() } else { text };
    serde_json::from_str(&text).map_err(|e| format!("resposta inesperada: {e}"))
}

/// Resposta 401 com token: a sessão salva não vale mais (o app volta para o login).
pub const SESSION_GONE: &str = "Sua sessão terminou. Entre de novo.";

fn js<T: Serialize>(v: &T) -> Option<String> {
    serde_json::to_string(v).ok()
}

/// Conexão com servidor + token, para não repetir argumentos.
#[derive(Clone)]
pub struct Api {
    pub base: String,
    pub token: String,
}

type R<T> = Result<T, String>;

// ---- antes de entrar ----
pub async fn login(base: &str, username: &str, password: &str, remember: bool) -> R<AuthResp> {
    let r = LoginReq { username: username.into(), password: password.into(), remember, two_factor: true };
    call("POST", base, "/auth/login", None, js(&r)).await
}
/// O servidor envia e-mail?
pub async fn auth_config(base: &str) -> R<AuthConfig> {
    call("GET", base, "/auth/config", None, None).await
}
/// Pede o e-mail com o link para criar uma senha nova.
pub async fn forgot(base: &str, email: &str) -> R<()> {
    call::<Health>("POST", base, "/auth/forgot", None, js(&ForgotReq { email: email.into() })).await.map(|_| ())
}
pub async fn mfa_verify(base: &str, ticket: &str, code: &str) -> R<AuthResp> {
    call("POST", base, "/auth/mfa/verify", None, js(&MfaCodeReq { ticket: ticket.into(), code: code.into() })).await
}
/// Manda o código da 2ª etapa para o e-mail da conta (para quem está sem o celular).
pub async fn mfa_send_email(base: &str, ticket: &str) -> R<()> {
    call::<Health>("POST", base, "/auth/mfa/email", None, js(&MfaTicketReq { ticket: ticket.into() })).await.map(|_| ())
}
pub async fn passkey_begin(base: &str, ticket: &str) -> R<PasskeyBegin> {
    call("POST", base, "/auth/passkey/begin", None, js(&MfaTicketReq { ticket: ticket.into() })).await
}
pub async fn passkey_verify(base: &str, req: &PasskeyLoginReq) -> R<AuthResp> {
    call("POST", base, "/auth/passkey/verify", None, js(req)).await
}
pub async fn invite_check(base: &str, code: &str) -> R<InvitePreview> {
    call("POST", base, "/auth/invite/check", None, js(&InviteCheckReq { code: code.into() })).await
}
pub async fn register(base: &str, r: &RegisterReq) -> R<AuthResp> {
    call("POST", base, "/auth/register", None, js(r)).await
}
pub async fn setup_start(base: &str, ticket: &str) -> R<MfaSetupResp> {
    call("POST", base, "/auth/mfa/setup/start", None, js(&MfaTicketReq { ticket: ticket.into() })).await
}
pub async fn setup_confirm(base: &str, ticket: &str, code: &str) -> R<AuthResp> {
    call("POST", base, "/auth/mfa/setup/confirm", None, js(&MfaCodeReq { ticket: ticket.into(), code: code.into() })).await
}

// ---- depois de entrar ----
impl Api {
    async fn get<T: DeserializeOwned>(&self, path: &str) -> R<T> {
        call("GET", &self.base, path, Some(&self.token), None).await
    }
    async fn send<T: DeserializeOwned, B: Serialize>(&self, method: &str, path: &str, body: Option<&B>) -> R<T> {
        call(method, &self.base, path, Some(&self.token), body.and_then(|b| js(b))).await
    }
    pub async fn me(&self) -> R<MeResp> { self.get("/me").await }
    pub async fn perms(&self) -> R<MyPerms> { self.get("/me/permissions").await }
    pub async fn roles(&self) -> R<Vec<RoleDef>> { self.get("/roles/all").await }
    pub async fn admin_roles(&self) -> R<Vec<RoleDef>> { self.get("/admin/roles").await }
    pub async fn guilds(&self) -> R<Vec<Guild>> { self.get("/guilds").await }
    pub async fn channels(&self, gid: Id) -> R<Vec<Channel>> { self.get(&format!("/guilds/{gid}/channels")).await }
    pub async fn categories(&self, gid: Id) -> R<Vec<Category>> { self.get(&format!("/guilds/{gid}/categories")).await }
    pub async fn move_channel(&self, cid: Id, category_id: Option<Id>, position: i32) -> R<()> {
        self.send::<_, MoveChannelReq>("PUT", &format!("/channels/{cid}/move"), Some(&MoveChannelReq { category_id, position })).await
    }
    pub async fn role_save(&self, id: Option<Id>, req: &RoleReq) -> R<RoleDef> {
        match id {
            Some(id) => self.send("PATCH", &format!("/admin/roles/{id}"), Some(req)).await,
            None => self.send("POST", "/admin/roles", Some(req)).await,
        }
    }
    pub async fn role_order(&self, order: Vec<Id>) -> R<Vec<RoleDef>> { self.send("PUT", "/admin/roles/order", Some(&RoleOrderReq { order })).await }
    pub async fn role_delete(&self, id: Id) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/roles/{id}"), None).await }
    pub async fn members(&self, gid: Id) -> R<Vec<MemberInfo>> { self.get(&format!("/guilds/{gid}/members")).await }
    pub async fn voice_states(&self, gid: Id) -> R<Vec<VoiceState>> { self.get(&format!("/guilds/{gid}/voice-states")).await }
    pub async fn dms(&self) -> R<DmHome> { self.get("/dms").await }
    pub async fn dm_people(&self) -> R<Vec<DmPerson>> { self.get("/dms/people").await }
    pub async fn dm_open(&self, username: &str) -> R<DmOpenResp> { self.send::<_, ()>("POST", &format!("/dms/{username}"), None).await }
    pub async fn messages(&self, cid: Id) -> R<Vec<Message>> { self.get(&format!("/channels/{cid}/messages?limit=60")).await }
    pub async fn send_msg(&self, cid: Id, content: &str, reply_to: Option<Id>) -> R<serde_json::Value> {
        self.send("POST", &format!("/channels/{cid}/messages"), Some(&SendMessageReq { content: content.into(), reply_to })).await
    }
    pub async fn edit_msg(&self, cid: Id, mid: Id, content: &str) -> R<()> {
        self.send::<_, EditMessageReq>("PATCH", &format!("/channels/{cid}/messages/{mid}"), Some(&EditMessageReq { content: content.into() })).await
    }
    pub async fn delete_msg(&self, cid: Id, mid: Id) -> R<()> { self.send::<_, ()>("DELETE", &format!("/channels/{cid}/messages/{mid}"), None).await }
    pub async fn react(&self, cid: Id, mid: Id, emoji: &str) -> R<()> {
        self.send::<_, ReactReq>("POST", &format!("/channels/{cid}/messages/{mid}/reactions"), Some(&ReactReq { emoji: emoji.into() })).await
    }
    pub async fn pin(&self, cid: Id, mid: Id, on: bool) -> R<()> {
        self.send::<_, ()>(if on { "PUT" } else { "DELETE" }, &format!("/channels/{cid}/messages/{mid}/pin"), None).await
    }
    pub async fn pins(&self, cid: Id) -> R<Vec<Message>> { self.get(&format!("/channels/{cid}/pins")).await }
    pub async fn look(&self) -> R<LookDto> { self.get("/me/look").await }
    pub async fn put_look(&self, data: &str) -> R<()> { self.send("PUT", "/me/look", Some(&LookDto { data: data.into() })).await }
    pub async fn two_factor_setup(&self) -> R<MfaSetupResp> { self.send::<_, ()>("POST", "/me/2fa/setup", None).await }
    pub async fn two_factor_confirm(&self, code: &str) -> R<RecoveryCodesResp> { self.send("POST", "/me/2fa/confirm", Some(&CodeReq { code: code.into() })).await }
    pub async fn two_factor_disable(&self, password: &str, code: &str) -> R<serde_json::Value> {
        self.send("POST", "/me/2fa/disable", Some(&DisableTwoFactorReq { password: password.into(), code: code.into() })).await
    }
    pub async fn typing(&self, cid: Id) -> R<serde_json::Value> { self.send::<_, ()>("POST", &format!("/channels/{cid}/typing"), None).await }
    pub async fn voice_token(&self, cid: Id) -> R<VoiceTokenResp> { self.send::<_, ()>("POST", &format!("/channels/{cid}/voice-token"), None).await }
    pub async fn voice_state(&self, cid: Option<Id>) -> R<serde_json::Value> {
        self.send("PUT", "/voice/state", Some(&VoiceStateReq { channel_id: cid, status: None })).await
    }
    pub async fn voice_status(&self, cid: Id, status: VoiceStatus) -> R<serde_json::Value> {
        self.send("PUT", "/voice/state", Some(&VoiceStateReq { channel_id: Some(cid), status: Some(status) })).await
    }
    pub async fn bio(&self, uid: Id) -> R<serde_json::Value> { self.get(&format!("/users/{uid}/bio")).await }
    pub async fn my_email(&self) -> R<EmailResp> { self.get("/me/email").await }
    pub async fn avatar_frames(&self) -> R<Vec<AvatarFrame>> { self.get("/avatar-frames").await }
    pub async fn profile_colors(&self) -> R<Vec<ProfileColors>> { self.get("/profile-colors").await }
    pub async fn set_frame(&self, frame: i32, color: &str, square: bool) -> R<()> {
        self.send("PUT", "/me/frame", Some(&serde_json::json!({ "frame": frame, "color": color, "square": square }))).await
    }
    pub async fn put_bio(&self, bio: &str) -> R<serde_json::Value> { self.send("PUT", "/me/bio", Some(&serde_json::json!({ "bio": bio }))).await }
    pub async fn update_me(&self, name: &str) -> R<User> { self.send("PATCH", "/me", Some(&UpdateMeReq { display_name: name.into() })).await }
    pub async fn sessions(&self) -> R<Vec<SessionInfo>> { self.get("/me/sessions").await }
    pub async fn end_session(&self, id: Id) -> R<()> { self.send::<_, ()>("DELETE", &format!("/me/sessions/{id}"), None).await }
    pub async fn end_others(&self) -> R<serde_json::Value> { self.send::<_, ()>("POST", "/me/sessions/end-others", None).await }
    pub async fn passkeys(&self) -> R<Vec<PasskeyInfo>> { self.get("/me/passkeys").await }
    pub async fn passkeys_list(&self) -> R<Vec<PasskeyInfo>> { self.get("/me/passkeys").await }
    pub async fn passkey_reg_begin(&self) -> R<PasskeyBegin> { self.send::<_, ()>("POST", "/me/passkeys/begin", None).await }
    pub async fn passkey_reg_finish(&self, req: &PasskeyFinishReq) -> R<PasskeyInfo> { self.send("POST", "/me/passkeys/finish", Some(req)).await }
    pub async fn passkey_remove(&self, id: Id) -> R<()> { self.send::<_, ()>("DELETE", &format!("/me/passkeys/{id}"), None).await }
    pub async fn rename_guild(&self, gid: Id, name: &str) -> R<Guild> { self.send("PATCH", &format!("/guilds/{gid}"), Some(&RenameGuildReq { name: name.into() })).await }
    pub async fn create_channel(&self, gid: Id, name: &str, kind: ChannelKind) -> R<Channel> {
        self.send("POST", &format!("/guilds/{gid}/channels"), Some(&CreateChannelReq { name: name.into(), kind, category_id: None })).await
    }
    pub async fn rename_channel(&self, cid: Id, name: &str) -> R<Channel> { self.send("PATCH", &format!("/channels/{cid}"), Some(&UpdateChannelReq { name: name.into() })).await }
    pub async fn create_category(&self, gid: Id, name: &str) -> R<Category> { self.send("POST", &format!("/guilds/{gid}/categories"), Some(&CreateCategoryReq { name: name.into() })).await }
    pub async fn rename_category(&self, id: Id, name: &str) -> R<serde_json::Value> { self.send("PATCH", &format!("/categories/{id}"), Some(&UpdateChannelReq { name: name.into() })).await }
    pub async fn delete_category(&self, id: Id) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/categories/{id}"), None).await }
    pub async fn delete_guild_icon(&self, gid: Id) -> R<Guild> { self.send::<_, ()>("DELETE", &format!("/guilds/{gid}/icon"), None).await }
    pub async fn move_category(&self, id: Id, position: i32) -> R<()> { self.send("PUT", &format!("/categories/{id}/move"), Some(&MoveCategoryReq { position })).await }
    pub async fn delete_guild_banner(&self, gid: Id) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/guilds/{gid}/banner"), None).await }
    pub async fn delete_channel(&self, cid: Id) -> R<()> { self.send::<_, ()>("DELETE", &format!("/channels/{cid}"), None).await }

    // ---- Administração (as mesmas rotas do app de PC) ----
    pub async fn overview(&self) -> R<Overview> { self.get("/admin/overview").await }
    pub async fn admin_users(&self) -> R<Vec<AdminUser>> { self.get("/admin/users").await }
    pub async fn crown(&self) -> R<CrownDto> { self.get("/crown").await }
    pub async fn set_crown(&self, icon: &str, pos: &str) -> R<CrownDto> { self.send("PUT", "/crown", Some(&CrownDto { user_id: 0, icon: icon.into(), pos: pos.into() })).await }
    pub async fn set_remote_access(&self, u: &str, allowed: bool) -> R<serde_json::Value> { self.send("PUT", &format!("/admin/users/{u}/remote"), Some(&RemoteAccess { allowed })).await }
    pub async fn member_dms(&self, u: &str) -> R<Vec<DmAdminRow>> { self.get(&format!("/admin/users/{u}/dms")).await }
    pub async fn member_dm_access(&self, u: &str) -> R<DmAccess> { self.get(&format!("/admin/users/{u}/dm-access")).await }
    pub async fn set_member_dm_access(&self, u: &str, mode: i16) -> R<serde_json::Value> { self.send("PUT", &format!("/admin/users/{u}/dm-access"), Some(&DmAccessReq { mode })).await }
    pub async fn member_dm_set(&self, u: &str, other: &str, what: &str, on: bool) -> R<serde_json::Value> { self.send::<_, ()>(if on { "PUT" } else { "DELETE" }, &format!("/admin/users/{u}/dms/{other}/{what}"), None).await }
    pub async fn member_dm_reset(&self, u: &str, other: &str) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/users/{u}/dms/{other}"), None).await }
    pub async fn user_activity(&self, u: &str) -> R<UserActivity> { self.get(&format!("/admin/users/{u}/activity")).await }
    pub async fn admin_update_profile(&self, u: &str, req: &AdminUpdateUserReq) -> R<AdminUser> { self.send("PATCH", &format!("/admin/users/{u}"), Some(req)).await }
    pub async fn set_disabled(&self, u: &str, disabled: bool) -> R<AdminUser> { self.send("PUT", &format!("/admin/users/{u}/disabled"), Some(&serde_json::json!({ "disabled": disabled }))).await }
    pub async fn assign_role(&self, u: &str, role: Id, add: bool) -> R<AdminUser> { self.send::<_, ()>(if add { "PUT" } else { "DELETE" }, &format!("/admin/users/{u}/roles/{role}"), None).await }
    pub async fn reset_password(&self, u: &str) -> R<serde_json::Value> { self.send::<_, ()>("POST", &format!("/admin/users/{u}/reset-password"), None).await }
    pub async fn reset_2fa(&self, u: &str) -> R<serde_json::Value> { self.send::<_, ()>("POST", &format!("/admin/users/{u}/reset-2fa"), None).await }
    /// Tira a foto ("avatar") ou o banner ("banner") de outra pessoa.
    pub async fn delete_user_image(&self, u: &str, what: &str) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/users/{u}/{what}"), None).await }
    pub async fn delete_user(&self, u: &str) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/users/{u}"), None).await }
    pub async fn invites(&self, closed: bool) -> R<Vec<AdminInvite>> { self.get(if closed { "/admin/invites?closed=true" } else { "/admin/invites" }).await }
    pub async fn create_invite(&self, req: &CreateInviteReq) -> R<InviteResp> { self.send("POST", "/admin/invites", Some(req)).await }
    pub async fn revoke_invite(&self, code: &str) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/invites/{code}"), None).await }
    pub async fn logs(&self, category: &str, action: &str, actor: &str, before: Option<Id>) -> R<Vec<AuditEntry>> {
        let mut q = "/admin/logs?limit=50".to_string();
        let enc = |s: &str| String::from(js_sys::encode_uri_component(s));
        if !action.is_empty() { q.push_str(&format!("&action={}", enc(action))); }
        if !actor.is_empty() { q.push_str(&format!("&actor={}", enc(actor))); }
        if !category.is_empty() { q.push_str(&format!("&category={category}")); }
        if let Some(b) = before { q.push_str(&format!("&before={b}")); }
        self.get(&q).await
    }
    pub async fn improvements(&self) -> R<ImprovementsList> { self.get("/admin/improvements").await }
    pub async fn add_improvement(&self, req: &ImprovementReq) -> R<Improvement> { self.send("POST", "/admin/improvements", Some(req)).await }
    pub async fn update_improvement(&self, id: Id, req: &ImprovementUpdateReq) -> R<Improvement> { self.send("PUT", &format!("/admin/improvements/{id}"), Some(req)).await }
    pub async fn delete_improvement_file(&self, id: Id, fid: Id) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/improvements/{id}/files/{fid}"), None).await }
    pub async fn delete_improvement(&self, id: Id) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/improvements/{id}"), None).await }
    pub async fn close_improvements(&self) -> R<CloseBatchResp> { self.send::<_, ()>("POST", "/admin/improvements/close", None).await }
    pub async fn reopen_improvement(&self, id: Id) -> R<Improvement> { self.send::<_, ()>("POST", &format!("/admin/improvements/{id}/reopen"), None).await }
    pub async fn media(&self, trash: bool, images: bool, page: i32, kind: &str) -> R<Vec<MediaItem>> { self.get(&format!("/admin/media?trash={trash}&images={images}&page={page}&kind={kind}")).await }
    pub async fn media_trash(&self, source: &str, id: Id) -> R<serde_json::Value> { self.send::<_, ()>("POST", &format!("/admin/media/{source}/{id}/trash"), None).await }
    pub async fn media_restore(&self, id: Id) -> R<serde_json::Value> { self.send::<_, ()>("POST", &format!("/admin/trash/{id}/restore"), None).await }
    pub async fn media_purge(&self, id: Id) -> R<serde_json::Value> { self.send::<_, ()>("DELETE", &format!("/admin/trash/{id}"), None).await }
    pub async fn empty_trash(&self, password: &str) -> R<serde_json::Value> { self.send("POST", "/admin/trash/empty", Some(&serde_json::json!({ "password": password }))).await }
    pub async fn health(&self) -> R<SystemHealth> { self.get("/admin/health").await }
    pub async fn health_notify(&self, on: bool) -> R<serde_json::Value> { self.send("PUT", "/admin/health/notify", Some(&serde_json::json!({ "on": on }))).await }
}
