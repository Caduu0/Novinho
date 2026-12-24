//! Rede e persistência do cliente. Tudo síncrono em threads: sem runtime async,
//! para manter RAM e CPU mínimos.

use std::{
    path::PathBuf,
    sync::mpsc::Sender,
    thread,
    time::Duration,
};

use novinho_proto::*;
use serde::{de::DeserializeOwned, Deserialize, Serialize};

pub use novinho_proto as proto;
pub mod invite;
pub mod prefs;
pub mod secret;
pub mod sync;
pub mod update;
pub mod view;

/// Prazo para enviar ou baixar arquivos.
const FILE_TIMEOUT: Duration = Duration::from_secs(300);

#[derive(Debug, Clone)]
pub struct Api {
    pub base: String,
    pub token: Option<String>,
    agent: ureq::Agent,
}

/// Como este aparelho aparece na lista de dispositivos da própria conta (só letras comuns: vai num
/// cabeçalho do pedido).
fn device_name() -> String {
    static NAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    NAME.get_or_init(|| device_label(&std::env::var("COMPUTERNAME").unwrap_or_default())).clone()
}

fn device_label(computer: &str) -> String {
    let computer: String = computer.chars().filter(|c| c.is_ascii_graphic()).take(40).collect();
    if computer.is_empty() {
        "Novinho em Windows".into()
    } else {
        format!("Novinho em Windows - {computer}")
    }
}

fn err_text(e: ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, resp) => resp
            .into_json::<ErrorResp>()
            .map(|e| e.error)
            .unwrap_or_else(|_| format!("erro HTTP {code}")),
        ureq::Error::Transport(t) => format!("sem conexão: {t}"),
    }
}

const BACKUP_TIMEOUT: Duration = Duration::from_secs(3600);

impl Api {
    pub fn new(base: &str, token: Option<String>) -> Self {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(15))
            .build();
        Self {
            base: base.trim_end_matches('/').to_string(),
            token,
            agent,
        }
    }

    fn req(&self, method: &str, path: &str) -> ureq::Request {
        let r = self.agent.request(method, &format!("{}{}", self.base, path)).set(DEVICE_HEADER, &device_name());
        match &self.token {
            Some(t) => r.set("Authorization", &format!("Bearer {t}")),
            None => r,
        }
    }

    fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, String> {
        self.req("GET", path)
            .call()
            .map_err(err_text)?
            .into_json()
            .map_err(|e| e.to_string())
    }

    fn post<B: Serialize, T: DeserializeOwned>(&self, path: &str, body: &B) -> Result<T, String> {
        self.req("POST", path)
            .send_json(serde_json::to_value(body).map_err(|e| e.to_string())?)
            .map_err(err_text)?
            .into_json()
            .map_err(|e| e.to_string())
    }

    /// Se a resposta trouxer a sessão, passa a usá-la. Sem `token`, falta a 2ª etapa.
    fn authenticate<B: Serialize>(&mut self, path: &str, body: &B) -> Result<AuthResp, String> {
        let r: AuthResp = self.post(path, body)?;
        if r.token.is_some() {
            self.token = r.token.clone();
        }
        Ok(r)
    }

    pub fn login(&mut self, username: &str, password: &str, remember: bool) -> Result<AuthResp, String> {
        self.authenticate(
            "/auth/login",
            &LoginReq { username: username.into(), password: password.into(), remember, two_factor: true },
        )
    }

    pub fn register(&mut self, username: &str, email: &str, password: &str, invite: &str, remember: bool) -> Result<AuthResp, String> {
        self.authenticate(
            "/auth/register",
            &RegisterReq { username: username.into(), password: password.into(), invite: invite.into(), email: email.into(), remember, two_factor: true },
        )
    }

    /// Os aparelhos conectados na minha conta.
    pub fn sessions(&self) -> Result<Vec<SessionInfo>, String> {
        self.get("/me/sessions")
    }
    /// Desconecta um aparelho da minha conta.
    pub fn end_session(&self, id: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/me/sessions/{id}")).call().map_err(err_text)?;
        Ok(())
    }
    /// Desconecta todos os meus outros aparelhos.
    pub fn end_other_sessions(&self) -> Result<(), String> {
        self.req("POST", "/me/sessions/end-others").call().map_err(err_text)?;
        Ok(())
    }
    /// "Sair": a sessão deste aparelho deixa de valer no servidor.
    pub fn logout(&self) -> Result<(), String> {
        self.req("POST", "/auth/logout").call().map_err(err_text)?;
        Ok(())
    }

    pub fn me(&self) -> Result<MeResp, String> {
        self.get("/me")
    }
    /// 2ª etapa do login: código do celular ou de recuperação.
    pub fn mfa_verify(&mut self, ticket: &str, code: &str) -> Result<AuthResp, String> {
        self.authenticate("/auth/mfa/verify", &MfaCodeReq { ticket: ticket.into(), code: code.into() })
    }
    /// Manda um código de 6 dígitos para o e-mail da conta (quem está sem o celular).
    pub fn mfa_send_email(&self, ticket: &str) -> Result<(), String> {
        self.post::<_, Health>("/auth/mfa/email", &MfaTicketReq { ticket: ticket.into() }).map(|_| ())
    }
    /// Ativação obrigatória no meio do login: pede a chave nova.
    pub fn mfa_setup_start(&self, ticket: &str) -> Result<MfaSetupResp, String> {
        self.post("/auth/mfa/setup/start", &MfaTicketReq { ticket: ticket.into() })
    }
    pub fn mfa_setup_confirm(&mut self, ticket: &str, code: &str) -> Result<AuthResp, String> {
        self.authenticate("/auth/mfa/setup/confirm", &MfaCodeReq { ticket: ticket.into(), code: code.into() })
    }
    // ----- chaves de segurança (WebAuthn) -----
    pub fn passkeys(&self) -> Result<Vec<PasskeyInfo>, String> {
        self.get("/me/passkeys")
    }
    pub fn passkey_begin(&self) -> Result<PasskeyBegin, String> {
        self.post("/me/passkeys/begin", &())
    }
    pub fn passkey_finish(&self, req: &PasskeyFinishReq) -> Result<PasskeyInfo, String> {
        self.post("/me/passkeys/finish", req)
    }
    pub fn passkey_remove(&self, id: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/me/passkeys/{id}")).call().map_err(err_text)?;
        Ok(())
    }
    /// Login: pede o desafio da chave de segurança.
    pub fn passkey_login_begin(&self, ticket: &str) -> Result<PasskeyBegin, String> {
        self.post("/auth/passkey/begin", &MfaTicketReq { ticket: ticket.into() })
    }
    pub fn passkey_login_verify(&mut self, req: &PasskeyLoginReq) -> Result<AuthResp, String> {
        self.authenticate("/auth/passkey/verify", req)
    }
    pub fn two_factor_setup(&self) -> Result<MfaSetupResp, String> {
        self.post("/me/2fa/setup", &())
    }
    /// Devolve os códigos de recuperação (só desta vez).
    pub fn two_factor_confirm(&self, code: &str) -> Result<Vec<String>, String> {
        Ok(self.post::<_, RecoveryCodesResp>("/me/2fa/confirm", &CodeReq { code: code.into() })?.recovery_codes)
    }
    pub fn two_factor_disable(&self, password: &str, code: &str) -> Result<(), String> {
        let _: Health = self.post("/me/2fa/disable", &DisableTwoFactorReq { password: password.into(), code: code.into() })?;
        Ok(())
    }
    /// Só o dono: o servidor manda uma senha temporária para o e-mail da pessoa.
    pub fn admin_reset_password(&self, username: &str) -> Result<(), String> {
        self.req("POST", &format!("/admin/users/{username}/reset-password"))
            .timeout(Duration::from_secs(30))
            .send_bytes(&[])
            .map_err(err_text)?;
        Ok(())
    }
    /// Só o dono: desliga o 2FA de outra pessoa.
    pub fn admin_reset_2fa(&self, username: &str) -> Result<(), String> {
        self.req("POST", &format!("/admin/users/{username}/reset-2fa")).send_bytes(&[]).map_err(err_text)?;
        Ok(())
    }
    pub fn guilds(&self) -> Result<Vec<Guild>, String> {
        self.get("/guilds")
    }
    pub fn channels(&self, guild: Id) -> Result<Vec<Channel>, String> {
        self.get(&format!("/guilds/{guild}/channels"))
    }
    pub fn categories(&self, guild: Id) -> Result<Vec<Category>, String> {
        self.get(&format!("/guilds/{guild}/categories"))
    }
    /// Quem pode ver o canal (`None` = todo mundo; servidor antigo também devolve `None`).
    pub fn channel_viewers(&self, channel: Id) -> Option<Vec<Id>> {
        self.get::<Option<Vec<Id>>>(&format!("/channels/{channel}/viewers")).ok().flatten()
    }
    pub fn members(&self, guild: Id) -> Result<Vec<MemberInfo>, String> {
        self.get(&format!("/guilds/{guild}/members"))
    }
    pub fn voice_states(&self, guild: Id) -> Result<Vec<VoiceState>, String> {
        self.get(&format!("/guilds/{guild}/voice-states"))
    }
    /// Informa ao servidor em qual canal de voz estou (`None` = saí).
    pub fn set_voice_state(&self, channel: Option<Id>, status: Option<VoiceStatus>) -> Result<(), String> {
        self.req("PUT", "/voice/state")
            .send_json(serde_json::to_value(VoiceStateReq { channel_id: channel, status }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    pub fn messages(&self, channel: Id) -> Result<Vec<Message>, String> {
        self.get(&format!("/channels/{channel}/messages?limit=50"))
    }
    /// Página anterior do histórico (até 100 mensagens antes de `before`).
    pub fn messages_before(&self, channel: Id, before: Id) -> Result<Vec<Message>, String> {
        self.get(&format!("/channels/{channel}/messages?limit=100&before={before}"))
    }
    pub fn send_message(&self, channel: Id, content: &str) -> Result<Message, String> {
        self.send_reply(channel, content, None)
    }
    /// Envia uma mensagem, opcionalmente respondendo a outra do mesmo canal.
    pub fn send_reply(&self, channel: Id, content: &str, reply_to: Option<Id>) -> Result<Message, String> {
        self.post(&format!("/channels/{channel}/messages"), &SendMessageReq { content: content.into(), reply_to })
    }
    /// Avisa que estou escrevendo no canal.
    pub fn typing(&self, channel: Id) -> Result<(), String> {
        self.req("POST", &format!("/channels/{channel}/typing")).call().map_err(err_text)?;
        Ok(())
    }
    /// Reage com um emoji (repetir tira a reação).
    pub fn react(&self, channel: Id, message: Id, emoji: &str) -> Result<(), String> {
        self.req("POST", &format!("/channels/{channel}/messages/{message}/reactions"))
            .send_json(serde_json::json!({ "emoji": emoji }))
            .map_err(err_text)?;
        Ok(())
    }
    /// Fixa ou desafixa uma mensagem (precisa de "Gerenciar mensagens").
    pub fn set_pinned(&self, channel: Id, message: Id, pin: bool) -> Result<(), String> {
        self.req(if pin { "PUT" } else { "DELETE" }, &format!("/channels/{channel}/messages/{message}/pin")).call().map_err(err_text)?;
        Ok(())
    }
    /// Mensagens fixadas do canal.
    pub fn pins(&self, channel: Id) -> Result<Vec<Message>, String> {
        self.get(&format!("/channels/{channel}/pins"))
    }
    /// Envia vários anexos numa mensagem só (até 10). Devolve a mensagem e o que o servidor recusou.
    pub fn send_attachments(&self, channel: Id, content: &str, files: &[(&str, &[u8])]) -> Result<AttachBatchResp, String> {
        let meta = AttachBatchMeta {
            content: content.into(),
            files: files.iter().map(|(n, b)| AttachBatchFile { name: n.to_string(), size: b.len() }).collect(),
        };
        let meta = serde_json::to_vec(&meta).map_err(|e| e.to_string())?;
        let bytes: Vec<u8> = files.iter().flat_map(|(_, b)| b.iter().copied()).collect();
        self.req("POST", &format!("/channels/{channel}/attachments/batch"))
            .timeout(FILE_TIMEOUT)
            .set("Content-Type", "application/octet-stream")
            .send_bytes(&pack_upload(&meta, &bytes))
            .map_err(err_text)?
            .into_json()
            .map_err(|e| e.to_string())
    }
    /// Envia uma mensagem com anexo. O prazo é maior: são até 25 MB.
    pub fn send_attachment(&self, channel: Id, name: &str, content: &str, data: &[u8]) -> Result<Message, String> {
        let meta = serde_json::to_vec(&AttachMeta { name: name.into(), content: content.into() }).map_err(|e| e.to_string())?;
        self.req("POST", &format!("/channels/{channel}/attachments"))
            .timeout(FILE_TIMEOUT)
            .set("Content-Type", "application/octet-stream")
            .send_bytes(&pack_upload(&meta, data))
            .map_err(err_text)?
            .into_json()
            .map_err(|e| e.to_string())
    }
    fn file(&self, path: &str) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let r = self.req("GET", path).timeout(FILE_TIMEOUT).call().map_err(err_text)?;
        let mut buf = Vec::new();
        r.into_reader().take(ATTACH_MAX_UNLIMITED as u64 + 1).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }
    /// Baixa o backup completo direto para o arquivo (só o Dono supremo).
    pub fn download_backup(&self, path: &std::path::Path) -> Result<(), String> {
        let r = self.req("GET", "/admin/backup").timeout(BACKUP_TIMEOUT).call().map_err(err_text)?;
        let size: Option<u64> = r.header("Content-Length").and_then(|v| v.parse().ok());
        // grava ao lado e só troca no fim: um download pela metade não estraga um backup antigo
        let part = path.with_extension("zip.parcial");
        let done = std::fs::File::create(&part)
            .and_then(|mut f| std::io::copy(&mut r.into_reader(), &mut f))
            .map_err(|e| format!("Não consegui salvar: {e}"))
            .and_then(|n| if size.is_some_and(|s| s != n) { Err("O download veio incompleto.".to_string()) } else { Ok(()) })
            .and_then(|()| std::fs::rename(&part, path).map_err(|e| format!("Não consegui salvar: {e}")));
        if done.is_err() {
            let _ = std::fs::remove_file(&part);
        }
        done
    }
    /// Envia um backup e troca os dados do servidor pelos dele.
    pub fn import_backup(&self, path: &std::path::Path) -> Result<(), String> {
        let file = std::fs::File::open(path).map_err(|e| format!("Não consegui abrir o arquivo: {e}"))?;
        let size = file.metadata().map_err(|e| e.to_string())?.len();
        self.req("POST", "/admin/backup/import")
            .timeout(BACKUP_TIMEOUT)
            .set("Content-Type", "application/zip")
            .set("Content-Length", &size.to_string())
            .send(file)
            .map_err(err_text)?;
        Ok(())
    }
    /// Bytes de um anexo do chat.
    pub fn attachment(&self, id: Id) -> Result<Vec<u8>, String> {
        self.file(&format!("/attachments/{id}"))
    }
    /// Uma página (24 itens) da Galeria ou da Lixeira.
    /// `kind`: "" (todas), "chat", "avatar", "banner" ou "print".
    pub fn media_list(&self, trash: bool, images: bool, page: i32, kind: &str) -> Result<Vec<MediaItem>, String> {
        self.get(&format!("/admin/media?trash={trash}&images={images}&page={page}&kind={kind}"))
    }
    pub fn media_bytes(&self, source: &str, id: Id) -> Result<Vec<u8>, String> {
        self.file(&format!("/admin/media/{source}/{id}"))
    }
    pub fn media_trash(&self, source: &str, id: Id) -> Result<(), String> {
        self.req("POST", &format!("/admin/media/{source}/{id}/trash")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn media_restore(&self, id: Id) -> Result<(), String> {
        self.req("POST", &format!("/admin/trash/{id}/restore")).call().map_err(err_text)?;
        Ok(())
    }
    /// Esvazia a Lixeira (só o dono; o servidor confere a senha).
    pub fn media_empty_trash(&self, password: &str) -> Result<(), String> {
        self.req("POST", "/admin/trash/empty").send_json(serde_json::json!({ "password": password })).map_err(err_text)?;
        Ok(())
    }
    /// Apaga de vez (só o dono).
    pub fn media_purge(&self, id: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/admin/trash/{id}")).call().map_err(err_text)?;
        Ok(())
    }
    /// Edita uma mensagem (só a própria).
    pub fn edit_message(&self, channel: Id, message: Id, content: &str) -> Result<(), String> {
        self.req("PATCH", &format!("/channels/{channel}/messages/{message}"))
            .send_json(serde_json::json!({ "content": content }))
            .map_err(err_text)?;
        Ok(())
    }
    /// Apaga uma mensagem (a própria, ou qualquer uma com "Gerenciar mensagens").
    pub fn delete_message(&self, channel: Id, message: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/channels/{channel}/messages/{message}")).call().map_err(err_text)?;
        Ok(())
    }
    /// Descrição (bio) do perfil de alguém.
    pub fn get_bio(&self, user: Id) -> Result<String, String> {
        let v: serde_json::Value = self.get(&format!("/users/{user}/bio"))?;
        Ok(v["bio"].as_str().unwrap_or_default().to_string())
    }
    pub fn set_bio(&self, bio: &str) -> Result<(), String> {
        self.req("PUT", "/me/bio").send_json(serde_json::json!({ "bio": bio })).map_err(err_text)?;
        Ok(())
    }
    pub fn my_look(&self) -> Result<String, String> {
        Ok(self.get::<proto::LookDto>("/me/look")?.data)
    }
    pub fn save_my_look(&self, data: &str) -> Result<(), String> {
        self.req("PUT", "/me/look").send_json(serde_json::json!({ "data": data })).map_err(err_text)?;
        Ok(())
    }
    pub fn my_files(&self) -> Result<Vec<proto::UserFile>, String> {
        self.get("/me/files")
    }
    pub fn my_file(&self, name: &str) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let r = self.req("GET", &format!("/me/files/{name}")).timeout(FILE_TIMEOUT).call().map_err(err_text)?;
        let mut data = Vec::new();
        r.into_reader().take(proto::USER_FILE_MAX as u64).read_to_end(&mut data).map_err(|e| e.to_string())?;
        Ok(data)
    }
    pub fn save_my_file(&self, name: &str, data: &[u8]) -> Result<(), String> {
        self.req("PUT", &format!("/me/files/{name}")).timeout(FILE_TIMEOUT).send_bytes(data).map_err(err_text)?;
        Ok(())
    }
    pub fn dm_home(&self) -> Result<proto::DmHome, String> {
        self.get("/dms")
    }
    pub fn dm_open(&self, username: &str) -> Result<Id, String> {
        let r = self.req("POST", &format!("/dms/{username}")).call().map_err(err_text)?;
        Ok(r.into_json::<proto::DmOpenResp>().map_err(|e| e.to_string())?.channel_id)
    }
    /// `what`: "block" ou "pin".
    pub fn dm_set(&self, username: &str, what: &str, on: bool) -> Result<(), String> {
        self.req(if on { "PUT" } else { "DELETE" }, &format!("/dms/{username}/{what}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn member_dms(&self, member: &str) -> Result<Vec<proto::DmAdminRow>, String> {
        self.get(&format!("/admin/users/{member}/dms"))
    }
    pub fn member_dm_access(&self, member: &str) -> Result<proto::DmAccess, String> {
        self.get(&format!("/admin/users/{member}/dm-access"))
    }
    pub fn set_member_dm_access(&self, member: &str, mode: i16) -> Result<(), String> {
        self.req("PUT", &format!("/admin/users/{member}/dm-access")).send_json(serde_json::json!({ "mode": mode })).map_err(err_text)?;
        Ok(())
    }
    pub fn member_dm_set(&self, member: &str, other: &str, what: &str, on: bool) -> Result<(), String> {
        self.req(if on { "PUT" } else { "DELETE" }, &format!("/admin/users/{member}/dms/{other}/{what}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn member_dm_reset(&self, member: &str, other: &str) -> Result<(), String> {
        self.req("DELETE", &format!("/admin/users/{member}/dms/{other}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn set_my_frame(&self, frame: i32, color: &str, square: bool) -> Result<(), String> {
        self.req("PUT", "/me/frame").send_json(serde_json::json!({ "frame": frame, "color": color, "square": square })).map_err(err_text)?;
        Ok(())
    }
    pub fn avatar_frames(&self) -> Result<Vec<proto::AvatarFrame>, String> {
        self.get("/avatar-frames")
    }
    pub fn profile_colors(&self) -> Result<Vec<ProfileColors>, String> {
        self.get("/profile-colors")
    }
    pub fn set_profile_colors(&self, avatar: &str, banner: &str) -> Result<(), String> {
        self.req("PUT", "/me/colors").send_json(serde_json::json!({ "avatar": avatar, "banner": banner })).map_err(err_text)?;
        Ok(())
    }
    /// Quem pode ver/entrar num canal (`kind` = "channel") ou categoria ("category"). Vazio = todos.
    pub fn get_access(&self, kind: &str, id: Id) -> Result<Vec<AccessRef>, String> {
        Ok(self.get::<AccessList>(&format!("/{}/{id}/access", access_plural(kind)))?.subjects)
    }
    pub fn set_access(&self, kind: &str, id: Id, subjects: Vec<AccessRef>) -> Result<(), String> {
        self.req("PUT", &format!("/{}/{id}/access", access_plural(kind)))
            .send_json(serde_json::to_value(AccessList { subjects }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    /// Envia a foto (`what` = "avatar") ou o banner ("banner") já reduzido (PNG/JPEG); `None` remove.
    pub fn set_image(&self, what: &str, data: Option<&[u8]>) -> Result<(), String> {
        let path = format!("/me/{what}");
        match data {
            Some(b) => self.req("PUT", &path).set("Content-Type", "application/octet-stream").send_bytes(b).map_err(err_text)?,
            None => self.req("DELETE", &path).call().map_err(err_text)?,
        };
        Ok(())
    }
    /// Troca (Some) ou remove (None) a foto ("avatar") ou o banner de outra pessoa. O servidor confere cargo e hierarquia.
    pub fn set_user_image(&self, username: &str, what: &str, data: Option<&[u8]>) -> Result<(), String> {
        let path = format!("/admin/users/{username}/{what}");
        match data {
            Some(b) => self.req("PUT", &path).set("Content-Type", "application/octet-stream").send_bytes(b).map_err(err_text)?,
            None => self.req("DELETE", &path).call().map_err(err_text)?,
        };
        Ok(())
    }
    /// Foto (`banner` = false) ou capa (`banner` = true) do servidor. `Ok(None)` = não tem.
    pub fn guild_image(&self, guild: Id, banner: bool) -> Result<Option<Vec<u8>>, String> {
        use std::io::Read;
        let what = if banner { "banner" } else { "icon" };
        match self.req("GET", &format!("/guilds/{guild}/{what}")).call() {
            Ok(r) => {
                let mut buf = Vec::new();
                r.into_reader().take(4 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
                Ok(Some(buf))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(err_text(e)),
        }
    }
    /// Troca (Some) ou remove (None) a foto ou a capa do servidor.
    pub fn set_guild_image(&self, guild: Id, banner: bool, data: Option<&[u8]>) -> Result<Guild, String> {
        let what = if banner { "banner" } else { "icon" };
        let path = format!("/guilds/{guild}/{what}");
        let r = match data {
            Some(b) => self.req("PUT", &path).set("Content-Type", "application/octet-stream").send_bytes(b).map_err(err_text)?,
            None => self.req("DELETE", &path).call().map_err(err_text)?,
        };
        r.into_json().map_err(|e| e.to_string())
    }
    /// Baixa a foto/banner de alguém. `Ok(None)` = a pessoa não tem.
    pub fn fetch_image(&self, what: &str, user: Id) -> Result<Option<Vec<u8>>, String> {
        use std::io::Read;
        match self.req("GET", &format!("/users/{user}/{what}")).call() {
            Ok(r) => {
                let mut buf = Vec::new();
                r.into_reader().take(4 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
                Ok(Some(buf))
            }
            Err(ureq::Error::Status(404, _)) => Ok(None),
            Err(e) => Err(err_text(e)),
        }
    }
    pub fn voice_token(&self, channel: Id) -> Result<VoiceTokenResp, String> {
        self.post(&format!("/channels/{channel}/voice-token"), &())
    }
    /// Convite para criar conta: só admin do Novinho (uso único).
    pub fn create_account_invite(&self) -> Result<InviteResp, String> {
        self.post("/admin/invites", &CreateInviteReq { uses: Some(1), email: None, days: None, send: false, account_hours: None })
    }
    /// Só o dono.
    pub fn set_role(&self, username: &str, role: Role) -> Result<User, String> {
        let r = self
            .req("PUT", &format!("/admin/users/{username}/role"))
            .send_json(serde_json::to_value(SetRoleReq { role }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn list_users(&self) -> Result<Vec<AdminUser>, String> {
        self.get("/admin/users")
    }
    /// Só o painel admin muda nome de usuário e e-mail (dono: qualquer conta; admin: membros).
    pub fn admin_update_user(&self, username: &str, new_username: Option<&str>, new_email: Option<&str>) -> Result<AdminUser, String> {
        self.admin_update_profile(username, AdminUpdateUserReq { username: new_username.map(Into::into), email: new_email.map(Into::into), display_name: None, bio: None })
    }
    /// Edita nome único, e-mail, apelido e descrição de uma conta de uma vez (janela de perfil do painel).
    pub fn admin_update_profile(&self, username: &str, body: AdminUpdateUserReq) -> Result<AdminUser, String> {
        let r = self
            .req("PATCH", &format!("/admin/users/{username}"))
            .send_json(serde_json::to_value(body).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn my_email(&self) -> Result<Option<String>, String> {
        Ok(self.get::<EmailResp>("/me/email")?.email)
    }
    /// O servidor tem SMTP? (liga "Enviar por e-mail" e "Esqueci a senha").
    pub fn auth_config(&self) -> Result<AuthConfig, String> {
        self.get("/auth/config")
    }
    /// Pede o e-mail de redefinição de senha (a resposta é a mesma exista a conta ou não).
    pub fn forgot_password(&self, email: &str) -> Result<(), String> {
        let _: Health = self.post("/auth/forgot", &ForgotReq { email: email.into() })?;
        Ok(())
    }
    /// Convite único: só serve para `email`, expira em `days`; `send` manda por e-mail (SMTP).
    pub fn create_single_invite(&self, email: &str, days: i32, send: bool) -> Result<InviteResp, String> {
        self.post(
            "/admin/invites",
            &CreateInviteReq { uses: None, email: Some(email.into()), days: Some(days), send, account_hours: None },
        )
    }
    pub fn delete_user(&self, username: &str) -> Result<(), String> {
        self.req("DELETE", &format!("/admin/users/{username}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn update_display_name(&self, name: &str) -> Result<User, String> {
        let r = self
            .req("PATCH", "/me")
            .send_json(serde_json::to_value(UpdateMeReq { display_name: name.into() }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn change_password(&self, current: &str, new: &str) -> Result<(), String> {
        self.req("PUT", "/me/password")
            .send_json(
                serde_json::to_value(ChangePasswordReq { current: current.into(), new: new.into() })
                    .map_err(|e| e.to_string())?,
            )
            .map_err(err_text)?;
        Ok(())
    }
    pub fn system_health(&self) -> Result<SystemHealth, String> {
        self.get("/admin/health")
    }
    pub fn set_health_notify(&self, on: bool) -> Result<(), String> {
        self.req("PUT", "/admin/health/notify").send_json(serde_json::json!({ "on": on })).map_err(err_text)?;
        Ok(())
    }
    pub fn overview(&self) -> Result<Overview, String> {
        self.get("/admin/overview")
    }
    /// `closed` = os que já não valem (usados, apagados ou vencidos).
    pub fn admin_invites(&self, closed: bool) -> Result<Vec<AdminInvite>, String> {
        self.get(if closed { "/admin/invites?closed=true" } else { "/admin/invites" })
    }
    pub fn remote_access(&self) -> Result<RemoteAccess, String> {
        self.get("/remote/access")
    }
    pub fn remote_request(&self, username: &str) -> Result<RemoteConnectResp, String> {
        self.post("/remote/requests", &RemoteRequestReq { username: username.into() })
    }
    pub fn remote_answer(&self, session: Id, allow: bool) -> Result<RemotePin, String> {
        self.post(&format!("/remote/sessions/{session}/answer"), &RemoteAnswerReq { allow })
    }
    pub fn remote_pin(&self, session: Id, pin: &str) -> Result<RemoteAnswerResp, String> {
        self.post(&format!("/remote/sessions/{session}/pin"), &RemotePin { pin: pin.into() })
    }
    pub fn remote_end(&self, session: Id) -> Result<(), String> {
        self.req("POST", &format!("/remote/sessions/{session}/end")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn set_remote_access(&self, username: &str, allowed: bool) -> Result<(), String> {
        self.req("PUT", &format!("/admin/users/{username}/remote"))
            .send_json(serde_json::to_value(RemoteAccess { allowed }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    pub fn user_activity(&self, username: &str) -> Result<UserActivity, String> {
        self.get(&format!("/admin/users/{username}/activity"))
    }
    pub fn revoke_invite(&self, code: &str) -> Result<(), String> {
        self.req("DELETE", &format!("/admin/invites/{code}")).call().map_err(err_text)?;
        Ok(())
    }
    /// Registro de auditoria, mais novo primeiro. `before` = id da última entrada já carregada.
    /// `category`: "admin", "activity" ou `None` (todos).
    pub fn logs(&self, action: Option<&str>, actor: Option<&str>, before: Option<Id>, category: Option<&str>) -> Result<Vec<AuditEntry>, String> {
        let mut req = self.req("GET", "/admin/logs").query("limit", "50");
        if let Some(c) = category {
            req = req.query("category", c);
        }
        if let Some(a) = action.filter(|a| !a.is_empty()) {
            req = req.query("action", a);
        }
        if let Some(a) = actor.filter(|a| !a.is_empty()) {
            req = req.query("actor", a);
        }
        if let Some(b) = before {
            req = req.query("before", &b.to_string());
        }
        req.call().map_err(err_text)?.into_json().map_err(|e| e.to_string())
    }
    /// Convite de conta com `uses` usos (1 a 100).
    pub fn create_account_invite_n(&self, uses: i32, days: Option<i32>) -> Result<InviteResp, String> {
        self.post("/admin/invites", &CreateInviteReq { uses: Some(uses), email: None, days, send: false, account_hours: None })
    }
    /// Convite temporário: a conta criada por ele é apagada depois de `hours` horas (1 a 24).
    pub fn create_temp_invite(&self, uses: i32, days: i32, hours: i32) -> Result<InviteResp, String> {
        self.post("/admin/invites", &CreateInviteReq { uses: Some(uses), email: None, days: Some(days), send: false, account_hours: Some(hours) })
    }
    /// Dados públicos de um convite (sem login): nome do servidor e nº de membros.
    pub fn invite_preview(&self, code: &str) -> Result<InvitePreview, String> {
        self.get(&format!("/invites/{code}/preview"))
    }
    /// Renomeia o servidor (dono/admin).
    pub fn rename_guild(&self, guild: Id, name: &str) -> Result<Guild, String> {
        let r = self
            .req("PATCH", &format!("/guilds/{guild}"))
            .send_json(serde_json::to_value(RenameGuildReq { name: name.into() }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn create_category(&self, guild: Id, name: &str) -> Result<Category, String> {
        self.post(&format!("/guilds/{guild}/categories"), &CreateCategoryReq { name: name.into() })
    }
    pub fn create_channel(&self, guild: Id, name: &str, kind: ChannelKind, category_id: Option<Id>) -> Result<Channel, String> {
        self.post(
            &format!("/guilds/{guild}/channels"),
            &CreateChannelReq { name: name.into(), kind, category_id },
        )
    }
    pub fn rename_channel(&self, channel: Id, name: &str) -> Result<Channel, String> {
        let r = self
            .req("PATCH", &format!("/channels/{channel}"))
            .send_json(serde_json::to_value(UpdateChannelReq { name: name.into() }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn delete_channel(&self, channel: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/channels/{channel}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn rename_category(&self, category: Id, name: &str) -> Result<(), String> {
        self.req("PATCH", &format!("/categories/{category}"))
            .send_json(serde_json::to_value(UpdateChannelReq { name: name.into() }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    /// Avisos por e-mail: minha preferência e se o servidor envia e-mail.
    pub fn notify_prefs(&self) -> Result<NotifyPrefs, String> {
        self.get("/me/notifications")
    }
    pub fn set_notify_email(&self, email: bool) -> Result<(), String> {
        self.req("PUT", "/me/notifications")
            .send_json(serde_json::to_value(NotifyPrefs { email, smtp: false }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    pub fn delete_category(&self, category: Id) -> Result<(), String> {

        self.req("DELETE", &format!("/categories/{category}")).call().map_err(err_text)?;
        Ok(())
    }
    /// Move um canal para `category` (None = sem categoria) na posição `position` entre os irmãos.
    pub fn move_channel(&self, channel: Id, category: Option<Id>, position: i32) -> Result<(), String> {
        self.req("PUT", &format!("/channels/{channel}/move"))
            .send_json(serde_json::to_value(MoveChannelReq { category_id: category, position }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    pub fn move_category(&self, category: Id, position: i32) -> Result<(), String> {
        self.req("PUT", &format!("/categories/{category}/move"))
            .send_json(serde_json::to_value(MoveCategoryReq { position }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    /// Muta/desmuta o microfone e/ou o fone de alguém na call, para todos.
    pub fn voice_mute(&self, username: &str, mic: Option<bool>, deaf: Option<bool>) -> Result<(), String> {
        self.req("POST", "/voice/mute")
            .send_json(serde_json::to_value(VoiceMuteReq { username: username.into(), mic, deaf }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    /// Desconecta (`None`) ou move alguém da call.
    pub fn voice_move(&self, username: &str, channel: Option<Id>) -> Result<(), String> {
        self.req("POST", "/voice/move")
            .send_json(serde_json::to_value(VoiceMoveReq { username: username.into(), channel_id: channel }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        Ok(())
    }
    /// Permissões efetivas de quem está logado.
    pub fn my_perms(&self) -> Result<Vec<String>, String> {
        Ok(self.get::<MyPerms>("/me/permissions")?.perms)
    }
    /// Ícone do Dono supremo ao lado do nome (vazio = oculto) e onde ele fica.
    pub fn crown(&self) -> Result<CrownDto, String> {
        self.get("/crown")
    }
    /// Troca o ícone ou a posição (só o Dono supremo consegue; o servidor confere).
    pub fn set_crown(&self, icon: &str, pos: &str) -> Result<CrownDto, String> {
        let r = self
            .req("PUT", "/crown")
            .send_json(serde_json::to_value(CrownDto { user_id: 0, icon: icon.into(), pos: pos.into() }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    /// Nome e cor dos cargos base (dono, admin, membro), para qualquer pessoa logada.
    pub fn base_roles(&self) -> Result<Vec<RoleDef>, String> {
        self.get("/roles/base")
    }
    pub fn list_roles(&self) -> Result<Vec<RoleDef>, String> {
        self.get("/admin/roles")
    }
    /// Todos os cargos (base e extras), do mais alto ao mais baixo, sem permissões.
    pub fn all_roles(&self) -> Result<Vec<RoleDef>, String> {
        self.get("/roles/all")
    }
    /// Salva a nova ordem dos cargos (ids do mais alto ao mais baixo; 1-3 são os cargos base).
    pub fn reorder_roles(&self, order: Vec<Id>) -> Result<Vec<RoleDef>, String> {
        let r = self
            .req("PUT", "/admin/roles/order")
            .send_json(serde_json::to_value(RoleOrderReq { order }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    /// Escolhe o cargo padrão do servidor (quem entra, ou fica sem cargo, recebe este).
    pub fn set_default_role(&self, role_id: Id) -> Result<Vec<RoleDef>, String> {
        self.req("PUT", "/admin/roles/default")
            .send_json(serde_json::to_value(DefaultRoleReq { role_id }).map_err(|e| e.to_string())?)
            .map_err(err_text)?
            .into_json()
            .map_err(|e| e.to_string())
    }
    pub fn create_role(&self, name: &str, color: &str, perms: Vec<String>, separate: bool, mentionable: bool) -> Result<RoleDef, String> {
        self.post(
            "/admin/roles",
            &RoleReq { name: name.into(), color: Some(color.into()), perms, separate: Some(separate), mentionable: Some(mentionable) },
        )
    }
    pub fn update_role(&self, id: Id, name: &str, color: &str, perms: Vec<String>, separate: bool, mentionable: bool) -> Result<RoleDef, String> {
        let r = self
            .req("PATCH", &format!("/admin/roles/{id}"))
            .send_json(
                serde_json::to_value(RoleReq { name: name.into(), color: Some(color.into()), perms, separate: Some(separate), mentionable: Some(mentionable) })
                    .map_err(|e| e.to_string())?,
            )
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn delete_role(&self, id: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/admin/roles/{id}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn assign_role(&self, username: &str, role: Id, add: bool) -> Result<AdminUser, String> {
        let path = format!("/admin/users/{username}/roles/{role}");
        let r = self.req(if add { "PUT" } else { "DELETE" }, &path).call().map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn set_disabled(&self, username: &str, disabled: bool) -> Result<AdminUser, String> {
        let r = self
            .req("PUT", &format!("/admin/users/{username}/disabled"))
            .send_json(serde_json::to_value(SetDisabledReq { disabled }).map_err(|e| e.to_string())?)
            .map_err(err_text)?;
        r.into_json().map_err(|e| e.to_string())
    }
    pub fn improvements(&self) -> Result<ImprovementsList, String> {
        self.get("/admin/improvements")
    }
    pub fn add_improvement(&self, body: &str, kind: &str, area: &str) -> Result<Improvement, String> {
        let v = serde_json::to_value(ImprovementReq {
            body: body.into(),
            kind: kind.into(),
            area: Some(area.to_string()).filter(|a| !a.trim().is_empty()),
        })
        .map_err(|e| e.to_string())?;
        self.req("POST", "/admin/improvements").send_json(v).map_err(err_text)?.into_json().map_err(|e| e.to_string())
    }
    pub fn update_improvement(&self, id: Id, body: &str, kind: &str, area: &str) -> Result<Improvement, String> {
        let v = serde_json::to_value(ImprovementUpdateReq { body: Some(body.into()), kind: Some(kind.into()), area: Some(area.into()) })
            .map_err(|e| e.to_string())?;
        self.req("PUT", &format!("/admin/improvements/{id}")).send_json(v).map_err(err_text)?.into_json().map_err(|e| e.to_string())
    }
    pub fn delete_improvement(&self, id: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/admin/improvements/{id}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn close_improvements(&self) -> Result<CloseBatchResp, String> {
        self.req("POST", "/admin/improvements/close").send_bytes(&[]).map_err(err_text)?.into_json().map_err(|e| e.to_string())
    }
    pub fn reopen_improvement(&self, id: Id) -> Result<Improvement, String> {
        self.req("POST", &format!("/admin/improvements/{id}/reopen")).send_bytes(&[]).map_err(err_text)?.into_json().map_err(|e| e.to_string())
    }
    /// Anexa um print (bytes de PNG/JPEG/GIF/WebP) a um pedido.
    pub fn add_improvement_file(&self, id: Id, name: &str, data: &[u8]) -> Result<Improvement, String> {
        let enc: String = name.bytes().map(|b| if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'_' { (b as char).to_string() } else { format!("%{b:02X}") }).collect();
        self.req("POST", &format!("/admin/improvements/{id}/files?name={enc}"))
            .set("Content-Type", "application/octet-stream")
            .send_bytes(data)
            .map_err(err_text)?
            .into_json()
            .map_err(|e| e.to_string())
    }
    pub fn delete_improvement_file(&self, id: Id, file: Id) -> Result<(), String> {
        self.req("DELETE", &format!("/admin/improvements/{id}/files/{file}")).call().map_err(err_text)?;
        Ok(())
    }
    pub fn fetch_improvement_file(&self, file: Id) -> Result<Vec<u8>, String> {
        use std::io::Read;
        let r = self.req("GET", &format!("/admin/improvement-files/{file}")).call().map_err(err_text)?;
        let mut buf = Vec::new();
        r.into_reader().take(8 * 1024 * 1024).read_to_end(&mut buf).map_err(|e| e.to_string())?;
        Ok(buf)
    }
}

/// Eventos para a UI, vindos do gateway.
#[derive(Debug)]
pub enum GatewayMsg {
    Event(Event),
    /// Conexão caiu; reconectando (a UI deve ressincronizar via REST).
    Disconnected,
}

/// Com o servidor mudo por este tempo (ele pergunta a cada poucos segundos), o app reconecta.
const QUIET_LIMIT: Duration = Duration::from_secs(40);

fn limit_silence(stream: &tungstenite::stream::MaybeTlsStream<std::net::TcpStream>, limit: Duration) -> bool {
    use tungstenite::stream::MaybeTlsStream;
    let tcp = match stream {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => &s.sock,
        _ => return false,
    };
    tcp.set_read_timeout(Some(limit)).is_ok()
}

/// Conecta ao gateway numa thread, com reconexão e backoff. A thread termina
/// quando o receptor é descartado.
pub fn spawn_gateway(base: &str, token: &str, tx: Sender<GatewayMsg>) {
    let ws_base = if let Some(rest) = base.strip_prefix("https://") {
        format!("wss://{rest}")
    } else {
        base.replacen("http://", "ws://", 1)
    };
    let url = format!("{}/gateway?token={token}", ws_base.trim_end_matches('/'));
    thread::spawn(move || {
        let mut backoff = 1u64;
        loop {
            let conn = tungstenite::connect(url.as_str());
            // Token recusado (conta desativada / sessão apagada): não adianta reconectar.
            if let Err(tungstenite::Error::Http(r)) = &conn {
                if r.status().as_u16() == 401 || r.status().as_u16() == 403 {
                    let _ = tx.send(GatewayMsg::Event(Event::SessionEnded));
                    return;
                }
            }
            if let Ok((mut ws, _)) = conn {
                backoff = 1;
                let mut watched = false;
                loop {
                    let incoming = ws.read();
                    // o servidor novo pergunta "você está aí?" o tempo todo: se ele ficar mudo, a conexão
                    // morreu sem avisar (rede caiu) e é hora de reconectar. Servidor antigo não pergunta.
                    if !watched && matches!(incoming, Ok(tungstenite::Message::Ping(_))) {
                        watched = limit_silence(ws.get_ref(), QUIET_LIMIT);
                    }
                    match incoming {
                        Ok(tungstenite::Message::Binary(b)) => {
                            if let Ok(ev) = rmp_serde::from_slice::<Event>(&b[..]) {
                                if tx.send(GatewayMsg::Event(ev)).is_err() {
                                    return;
                                }
                            }
                        }
                        Ok(_) => {}
                        Err(_) => break,
                    }
                }
            }
            if tx.send(GatewayMsg::Disconnected).is_err() {
                return;
            }
            thread::sleep(Duration::from_secs(backoff));
            backoff = (backoff * 2).min(30);
        }
    });
}

// ---------- sessão salva ----------

/// Sessão em memória (token em texto puro só aqui; em disco ele vai criptografado).
pub struct SavedSession {
    pub server: String,
    pub token: String,
}

/// Formato do arquivo: `token_dpapi` (hex do token protegido). `token` puro só existe em arquivos
/// de versões antigas; é lido uma vez e regravado já protegido.
#[derive(Serialize, Deserialize)]
struct SessionFile {
    server: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token_dpapi: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    token: Option<String>,
}

fn session_path() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("Novinho").join("session.json"))
}

pub fn load_session() -> Option<SavedSession> {
    let text = std::fs::read_to_string(session_path()?).ok()?;
    let f: SessionFile = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    if let Some(hex) = f.token_dpapi {
        let token = String::from_utf8(secret::unprotect(&secret::from_hex(&hex)?)?).ok()?;
        return Some(SavedSession { server: f.server, token });
    }
    // arquivo antigo (token em texto puro): migra para o formato protegido
    let s = SavedSession { server: f.server, token: f.token? };
    save_session(&s);
    Some(s)
}

pub fn save_session(s: &SavedSession) {
    let Some(p) = session_path() else { return };
    // Se o Windows não conseguir proteger, NÃO grava o token em texto puro: é só pedir o login de novo.
    let Some(enc) = secret::protect(s.token.as_bytes()) else {
        let _ = std::fs::remove_file(&p);
        return;
    };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let file = SessionFile { server: s.server.clone(), token_dpapi: Some(secret::to_hex(&enc)), token: None };
    let _ = std::fs::write(p, serde_json::to_string(&file).unwrap_or_default());
}

pub fn clear_session() {
    if let Some(p) = session_path() {
        let _ = std::fs::remove_file(p);
    }
}

#[cfg(test)]
mod session_tests {
    use super::*;

    #[test]
    fn nome_do_aparelho_vai_so_com_letras_comuns() {
        assert_eq!(device_label("PC-DA-ANA"), "Novinho em Windows - PC-DA-ANA");
        assert_eq!(device_label("PÇ\r\n 1"), "Novinho em Windows - P1");
        assert_eq!(device_label(""), "Novinho em Windows");
    }

    /// Único teste que mexe em APPDATA (os outros não leem esta variável).
    #[test]
    fn session_is_encrypted_and_old_plaintext_migrates() {
        let dir = std::env::temp_dir().join(format!("novinho-sess-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("Novinho")).unwrap();
        std::env::set_var("APPDATA", &dir);
        let file = dir.join("Novinho").join("session.json");

        save_session(&SavedSession { server: "https://x".into(), token: "TOKEN-SECRETO-XYZ".into() });
        let raw = std::fs::read_to_string(&file).unwrap();
        assert!(!raw.contains("TOKEN-SECRETO-XYZ"), "o token não pode ir em texto puro");
        let s = load_session().unwrap();
        assert_eq!((s.server.as_str(), s.token.as_str()), ("https://x", "TOKEN-SECRETO-XYZ"));

        // arquivo de versão antiga, com o token em texto puro
        std::fs::write(&file, r#"{"server":"https://y","token":"VELHO-123"}"#).unwrap();
        assert_eq!(load_session().unwrap().token, "VELHO-123");
        assert!(!std::fs::read_to_string(&file).unwrap().contains("VELHO-123"), "deve ter sido regravado protegido");
        assert_eq!(load_session().unwrap().token, "VELHO-123");

        // arquivo adulterado: sem sessão, sem pânico
        std::fs::write(&file, r#"{"server":"https://y","token_dpapi":"00ff"}"#).unwrap();
        assert!(load_session().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// "channel" -> "channels", "category" -> "categories" (as rotas de acesso são no plural).
fn access_plural(kind: &str) -> &'static str {
    if kind == "category" { "categories" } else { "channels" }
}
