//! Tipos e mensagens compartilhadas entre cliente e servidor.
//! REST usa JSON; o gateway WebSocket usa MessagePack (frames binários).

use serde::{Deserialize, Serialize};

mod files;
pub use files::*;

/// ID snowflake (63 bits úteis). Clientes são todos Rust, então i64 em JSON é seguro.
pub type Id = i64;

/// Aparência da conta, como o app guarda (JSON). Vazio = nunca salvou.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookDto {
    #[serde(default)]
    pub data: String,
}

/// Arquivo da conta guardado no servidor. `hash` vazio = removido.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UserFile {
    pub name: String,
    pub hash: String,
}

/// Maior arquivo de conta (plano de fundo ou som).
pub const USER_FILE_MAX: usize = 3 * 1024 * 1024;

/// Arquivo de cada som trocável, na ordem da tela de Sons.
pub const SOUND_FILES: [&str; 12] = [
    "join.wav", "leave.wav", "peer-join.wav", "peer-leave.wav", "mic-mute.wav", "mic-unmute.wav",
    "deaf-mute.wav", "deaf-unmute.wav", "watch-start.wav", "watch-stop.wav", "message.wav", "mention.wav",
];

/// Só os arquivos que o app conhece.
pub fn valid_user_file(name: &str) -> bool {
    matches!(name, "wallpaper.jpg" | "message.wav" | "mention.wav")
        // os outros sons ficam só no PC da pessoa; o nome precisa ser conhecido para ter onde gravar
        || SOUND_FILES.contains(&name)
        || name
            .strip_prefix("wallpaper.c")
            .and_then(|r| r.strip_suffix(".jpg"))
            .is_some_and(|id| !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit()))
}

/// Impressão curta do conteúdo, para saber se mudou ("" = vazio).
pub fn file_hash(data: &[u8]) -> String {
    if data.is_empty() {
        return String::new();
    }
    let fnv = data.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100_0000_01b3));
    format!("{}-{fnv:016x}", data.len())
}

/// Molduras de foto: 0 sem, 1 a 4 cores antigas, 5 RGB animado, 6 cor escolhida.
pub const FRAMES: i32 = 6;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FrameReq {
    pub frame: i32,
    /// Cor "#rrggbb" da moldura 6. Ausente = não mexe (apps antigos).
    #[serde(default)]
    pub color: Option<String>,
    /// Foto quadrada. Ausente = não mexe.
    #[serde(default)]
    pub square: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AvatarFrame {
    pub username: String,
    pub frame: i32,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub square: bool,
}

/// Ícone que aparece ao lado do nome do Dono supremo. Vazio = oculto.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CrownDto {
    /// Id da conta do Dono supremo (a primeira cadastrada). Só o servidor define; ao salvar é ignorado.
    #[serde(default)]
    pub user_id: Id,
    pub icon: String,
    /// "after" (depois do nome), "before" (antes do nome) ou "photo" (no canto da foto).
    #[serde(default)]
    pub pos: String,
}

pub const CROWN_POSITIONS: [&str; 3] = ["after", "before", "photo"];

/// Ícones aceitos para o Dono supremo.
pub const CROWN_ICONS: [&str; 5] = ["crown", "star", "diamond", "bolt", "heart"];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Health {
    pub status: String,
    pub version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct User {
    pub id: Id,
    pub username: String,
    pub display_name: String,
    #[serde(default)]
    pub role: Role,
    /// Foto de perfil (ainda não usada; futuro upload). `None` = iniciais.
    #[serde(default)]
    pub avatar: Option<String>,
}

/// Cargo global no Novinho (não confundir com cargo dentro de um servidor).
/// - `Owner`: faz tudo, inclusive definir outros donos/admins e remover contas.
/// - `Admin`: gera convites de conta e gerencia só `Member`s.
/// - `Member`: gerencia apenas a si mesmo.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Admin,
    #[default]
    Member,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Owner => "owner",
            Role::Admin => "admin",
            Role::Member => "member",
        }
    }
    pub fn parse(s: &str) -> Role {
        match s {
            "owner" => Role::Owner,
            "admin" => Role::Admin,
            _ => Role::Member,
        }
    }
    /// Pode gerar convite de conta.
    pub fn can_invite_accounts(self) -> bool {
        self != Role::Member
    }
    /// Pode gerenciar (remover) a conta `target`. Dono: qualquer; admin: só membro.
    pub fn can_manage(self, target: Role) -> bool {
        match self {
            Role::Owner => true,
            Role::Admin => target == Role::Member,
            Role::Member => false,
        }
    }
}

/// Permissões administrativas, concedidas uma a uma por cargo. Dono tem todas;
/// admin tem todas menos `ManageRoles`; membro começa sem nenhuma.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Perm {
    AdminPanel,
    // abas do painel de administração (só valem junto com AdminPanel)
    AdminTabOverview,
    AdminTabMembers,
    AdminTabInvites,
    AdminTabRoles,
    AdminTabLogs,
    AdminTabChannels,
    AdminTabImprove,
    AdminTabGallery,
    AdminTabTrash,
    AdminTabHealth,
    /// Editar o servidor: nome, foto e capa (o dono sempre pode).
    EditServer,
    ManageChannels,
    CreateInvites,
    RevokeInvites,
    EditUsers,
    DisableUsers,
    DeleteUsers,
    ManageRoles,
    ViewLogs,
    MoveMembers,
    ManageMessages,
    AnimatedBanner,
    MuteMembers,
    CustomBackground,
    IgnoreLimits,
    RequireTwoFactor,
    ReceiveAdminMail,
    /// Conversar, fixar e bloquear em mensagens diretas (os dois lados precisam ter).
    DirectMessages,
    /// Aba DM no cartão do membro: bloqueio, fixado e reset. Nunca as mensagens.
    ManageDms,
    /// Usar o acesso remoto (pedir para controlar o PC de quem está na mesma call).
    RemoteAccess,
    /// VIP, uma permissão para cada coisa: temas prontos, cores, cantos, fonte, moldura e sons.
    VipThemes,
    VipColors,
    VipCorners,
    VipFont,
    VipFrame,
    VipSounds,
    /// VIP: mensagens em balão, densidade, tamanho da fonte e tamanho da interface.
    VipLayout,
}

impl Perm {
    pub const ALL: [Perm; 38] = [

        Perm::AdminPanel,
        Perm::AdminTabOverview,
        Perm::AdminTabMembers,
        Perm::AdminTabInvites,
        Perm::AdminTabRoles,
        Perm::AdminTabLogs,
        Perm::AdminTabChannels,
        Perm::AdminTabImprove,
        Perm::AdminTabGallery,
        Perm::AdminTabTrash,
        Perm::AdminTabHealth,
        Perm::EditServer,
        Perm::ManageChannels,
        Perm::CreateInvites,
        Perm::RevokeInvites,
        Perm::EditUsers,
        Perm::DisableUsers,
        Perm::DeleteUsers,
        Perm::ManageRoles,
        Perm::ViewLogs,
        Perm::MoveMembers,
        Perm::ManageMessages,
        Perm::AnimatedBanner,
        Perm::MuteMembers,
        Perm::CustomBackground,
        Perm::IgnoreLimits,
        Perm::RequireTwoFactor,
        Perm::ReceiveAdminMail,
        Perm::DirectMessages,
        Perm::ManageDms,
        Perm::RemoteAccess,
        Perm::VipThemes,
        Perm::VipColors,
        Perm::VipCorners,
        Perm::VipFont,
        Perm::VipFrame,
        Perm::VipSounds,
        Perm::VipLayout,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Perm::AdminPanel => "admin_panel",
            Perm::AdminTabOverview => "admin_tab_overview",
            Perm::AdminTabMembers => "admin_tab_members",
            Perm::AdminTabInvites => "admin_tab_invites",
            Perm::AdminTabRoles => "admin_tab_roles",
            Perm::AdminTabLogs => "admin_tab_logs",
            Perm::AdminTabChannels => "admin_tab_channels",
            Perm::AdminTabImprove => "admin_tab_improve",
            Perm::AdminTabGallery => "admin_tab_gallery",
            Perm::AdminTabTrash => "admin_tab_trash",
            Perm::AdminTabHealth => "admin_tab_health",
            Perm::EditServer => "edit_server",
            Perm::ManageChannels => "manage_channels",
            Perm::CreateInvites => "create_invites",
            Perm::RevokeInvites => "revoke_invites",
            Perm::EditUsers => "edit_users",
            Perm::DisableUsers => "disable_users",
            Perm::DeleteUsers => "delete_users",
            Perm::ManageRoles => "manage_roles",
            Perm::ViewLogs => "view_logs",
            Perm::MoveMembers => "move_members",
            Perm::ManageMessages => "manage_messages",
            Perm::AnimatedBanner => "animated_banner",
            Perm::MuteMembers => "mute_members",
            Perm::CustomBackground => "custom_background",
            Perm::IgnoreLimits => "ignore_limits",
            Perm::RequireTwoFactor => "require_two_factor",
            Perm::ReceiveAdminMail => "receive_admin_mail",
            Perm::DirectMessages => "direct_messages",
            Perm::ManageDms => "manage_dms",
            Perm::RemoteAccess => "remote_access",
            Perm::VipThemes => "vip_themes",
            Perm::VipColors => "vip_colors",
            Perm::VipCorners => "vip_corners",
            Perm::VipFont => "vip_font",
            Perm::VipFrame => "vip_frame",
            Perm::VipSounds => "vip_sounds",
            Perm::VipLayout => "vip_layout",
        }
    }
    pub fn parse(s: &str) -> Option<Perm> {
        Perm::ALL.into_iter().find(|p| p.as_str() == s)
    }
    pub fn label(self) -> &'static str {
        match self {
            Perm::AdminPanel => "Ver o painel de administração",
            Perm::AdminTabOverview => "Aba Visão geral",
            Perm::AdminTabMembers => "Aba Membros",
            Perm::AdminTabInvites => "Aba Convites",
            Perm::AdminTabRoles => "Aba Cargos",
            Perm::AdminTabLogs => "Aba Logs",
            Perm::AdminTabChannels => "Aba Canais",
            Perm::AdminTabImprove => "Aba Melhorias",
            Perm::AdminTabGallery => "Aba Galeria",
            Perm::AdminTabTrash => "Aba Lixeira",
            Perm::AdminTabHealth => "Aba Saúde do Sistema",
            Perm::EditServer => "Editar servidor",
            Perm::ManageChannels => "Criar, editar e excluir canais e categorias",
            Perm::CreateInvites => "Criar convites",
            Perm::RevokeInvites => "Revogar convites",
            Perm::EditUsers => "Editar nome e e-mail de usuários",
            Perm::DisableUsers => "Desativar usuários",
            Perm::DeleteUsers => "Excluir usuários",
            Perm::ManageRoles => "Criar cargos e atribuí-los",
            Perm::ViewLogs => "Ver os logs",
            Perm::MoveMembers => "Desconectar e mover pessoas nas chamadas de voz",
            Perm::ManageMessages => "Gerenciar mensagens",
            Perm::AnimatedBanner => "GIF animado",
            Perm::MuteMembers => "Mutar microfone e fone de outras pessoas na call",
            Perm::CustomBackground => "Plano de fundo personalizado",
            Perm::IgnoreLimits => "Ignorar limites",
            Perm::RequireTwoFactor => "2 Fatores obrigatório",
            Perm::ReceiveAdminMail => "Receber e-mails de administração",
            Perm::DirectMessages => "Mensagens diretas",
            Perm::ManageDms => "Gerenciar DMs",
            Perm::RemoteAccess => "Acesso remoto",
            Perm::VipThemes => "Temas prontos",
            Perm::VipColors => "Cores do app",
            Perm::VipCorners => "Cantos",
            Perm::VipFont => "Fonte",
            Perm::VipFrame => "Moldura e foto quadrada",
            Perm::VipSounds => "Sons personalizados",
            Perm::VipLayout => "Layout",
        }
    }
    /// Permissão que libera a aba `i` do painel (0 Visão geral, 1 Membros, 2 Convites, 3 Cargos,
    /// 4 Logs, 5 Canais, 6 Melhorias, 7 Galeria, 8 Lixeira).
    pub fn tab(i: usize) -> Option<Perm> {
        Perm::ALL.get(i + 1).copied().filter(|p| p.is_tab())
    }
    /// É uma permissão de aba do painel (sub-opção de `AdminPanel`)?
    pub fn is_tab(self) -> bool {
        self.as_str().starts_with("admin_tab_")
    }
    /// Permissões do cargo base.
    pub fn base(role: Role) -> Vec<Perm> {
        match role {
            Role::Owner => Perm::ALL.to_vec(),
            // Galeria, Lixeira, "Ignorar limites", "2 Fatores obrigatório" o dono liga à mão
            Role::Admin => Perm::ALL
                .into_iter()
                .filter(|p| !matches!(p, Perm::ManageRoles | Perm::AdminTabGallery | Perm::AdminTabTrash | Perm::AdminTabHealth | Perm::IgnoreLimits | Perm::RequireTwoFactor | Perm::DirectMessages | Perm::ManageDms | Perm::RemoteAccess))
                .collect(),
            Role::Member => Vec::new(),
        }
    }
}

/// Cargo personalizado (ex.: "Amigo") com suas permissões.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleDef {
    pub id: Id,
    pub name: String,
    pub color: String,
    pub perms: Vec<String>,
    /// Quantas contas têm o cargo.
    #[serde(default)]
    pub members: i64,
    /// "" = cargo personalizado; "owner" / "admin" / "member" = cargo base (ids 1, 2 e 3).
    #[serde(default)]
    pub base: String,
    /// Ordem na hierarquia: 0 = mais alto (Dono). Menor número manda em maior.
    #[serde(default)]
    pub position: i32,
    /// Quem tem o cargo aparece num grupo próprio na lista de membros.
    #[serde(default)]
    pub separate: bool,
    /// Qualquer pessoa pode marcar este cargo (@cargo) no chat.
    #[serde(default)]
    pub mentionable: bool,
    /// É o cargo padrão do servidor (quem entra, ou fica sem cargo, recebe este).
    #[serde(default)]
    pub is_default: bool,
}

/// Troca o cargo padrão do servidor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DefaultRoleReq {
    pub role_id: Id,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleReq {
    pub name: String,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub perms: Vec<String>,
    /// `None` = não muda (em cargo novo: desligado).
    #[serde(default)]
    pub separate: Option<bool>,
    #[serde(default)]
    pub mentionable: Option<bool>,
}

/// Nova ordem dos cargos (do mais alto ao mais baixo). Ids 1-3 são os cargos base.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoleOrderReq {
    pub order: Vec<Id>,
}

/// Permissões efetivas de quem pergunta (cargo base + cargos personalizados).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MyPerms {
    pub perms: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetDisabledReq {
    pub disabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateChannelReq {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Guild {
    pub id: Id,
    pub name: String,
    pub owner_id: Id,
    /// Quando a foto do servidor mudou (0 = sem foto). A imagem vem de `GET /guilds/{id}/icon`.
    #[serde(default)]
    pub icon_at: i64,
    /// Quando a capa do servidor mudou (0 = sem capa). A imagem vem de `GET /guilds/{id}/banner`.
    #[serde(default)]
    pub banner_at: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ChannelKind {
    Text,
    Voice,
}

impl ChannelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ChannelKind::Text => "text",
            ChannelKind::Voice => "voice",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "text" => Some(ChannelKind::Text),
            "voice" => Some(ChannelKind::Voice),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Channel {
    pub id: Id,
    pub guild_id: Id,
    pub name: String,
    pub kind: ChannelKind,
    #[serde(default)]
    pub category_id: Option<Id>,
    #[serde(default)]
    pub position: i32,
    /// Só alguns cargos ou pessoas entram (o app mostra um cadeado).
    #[serde(default)]
    pub restricted: bool,
    /// Mensagem mais nova do canal (para saber se há algo não lido).
    #[serde(default)]
    pub last_message_id: Option<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Category {
    pub id: Id,
    pub guild_id: Id,
    pub name: String,
    pub position: i32,
}

/// Membro de um servidor com presença (online = tem conexão no gateway).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MemberInfo {
    pub user: User,
    pub online: bool,
    /// Ids de todos os cargos da conta (o base entra com o id 1, 2 ou 3).
    #[serde(default)]
    pub roles: Vec<Id>,
    /// Conta desativada: não aparece na lista de membros.
    #[serde(default)]
    pub disabled: bool,
    /// Quando a conta foi criada (ms; 0 = servidor antigo). Alimenta o "No Novinho desde".
    #[serde(default)]
    pub joined_at: i64,
    /// Por onde está online agora: vazio = app de PC (ou offline), "mobile" = site no celular,
    /// "pc" = site no computador, "web" = navegador sem identificar.
    #[serde(default)]
    pub platform: String,
}

/// O que o app da própria pessoa informa sobre ela na call. O servidor repassa a todos, para os
/// ícones aparecerem também para quem está fora da chamada.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VoiceStatus {
    pub self_mute: bool,
    pub self_deaf: bool,
    /// Entrou na call sem microfone / sem fone no computador.
    pub no_mic: bool,
    pub no_speaker: bool,
    /// Nome de exibição de quem está com a transmissão aberta (vazio = ninguém).
    pub watching: String,
    /// Está transmitindo a tela (o "AO VIVO" para quem está fora da chamada).
    pub sharing: bool,
    /// De onde a pessoa está na call: vazio = app de PC, "mobile" = site no celular,
    /// "pc" = site no computador, "web" = navegador que não deu para identificar.
    pub platform: String,
}

/// Cores escolhidas para a foto e o banner sem imagem ("#rrggbb"; vazio = automática).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ProfileColors {
    pub user_id: Id,
    pub avatar: String,
    pub banner: String,
}

/// Quem está em qual canal de voz.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceState {
    pub channel_id: Id,
    pub user: User,
    /// Mutado por um moderador (microfone / fone). Só vem na consulta REST.
    #[serde(default)]
    pub forced_mic: bool,
    #[serde(default)]
    pub forced_deaf: bool,
    #[serde(default)]
    pub status: VoiceStatus,
    /// Início da estadia na call (ms). Sair e voltar em até 5 minutos não muda; é por ele que cada
    /// app sabe se o mudo "só para mim" ainda vale (ver `drop_old_mutes`). 0 = não dá para saber
    /// (servidor antigo ou recém-ligado). Só vem na consulta REST.
    #[serde(default)]
    pub since: i64,
}

/// Mudo "só para mim": pessoa (id) → (início da minha estadia, início da estadia dela) quando foi ligado.
pub type MuteMarks = std::collections::BTreeMap<String, (i64, i64)>;

/// Confere os mudos "só para mim" com quem está na call agora. Um mudo acaba quando eu ou a pessoa
/// voltamos depois de mais de 5 minutos fora (o servidor começa outra estadia). Devolve quem deixou
/// de estar mudo; `marks` passa a ter a estadia dos que continuam.
pub fn drop_old_mutes<'a>(muted: impl IntoIterator<Item = &'a String>, marks: &mut MuteMarks, states: &[VoiceState], me: Id) -> Vec<String> {
    let since = |id: Id| states.iter().find(|v| v.user.id == id).map(|v| v.since);
    let muted: Vec<&String> = muted.into_iter().collect();
    marks.retain(|id, _| muted.contains(&id));
    let Some(mine) = since(me) else { return Vec::new() };
    let mut gone = Vec::new();
    for id in muted {
        let Some(theirs) = id.parse().ok().and_then(since) else { continue };
        match marks.get(id) {
            None => {
                marks.insert(id.clone(), (mine, theirs));
            }
            Some(&(m, t)) if (mine != 0 && mine != m) || (theirs != 0 && theirs != t) => {
                marks.remove(id);
                gone.push(id.clone());
            }
            Some(_) => {}
        }
    }
    gone
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceMoveReq {
    pub username: String,
    /// `None` = desconectar da call.
    pub channel_id: Option<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceMuteReq {
    pub username: String,
    /// `Some(true)` muta o microfone da pessoa para todos; `None` não mexe.
    pub mic: Option<bool>,
    /// `Some(true)` muta o fone (a pessoa deixa de ouvir); `None` não mexe.
    pub deaf: Option<bool>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveChannelReq {
    pub category_id: Option<Id>,
    pub position: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MoveCategoryReq {
    pub position: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceStateReq {
    /// `None` = saiu da voz.
    pub channel_id: Option<Id>,
    #[serde(default)]
    pub status: Option<VoiceStatus>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateCategoryReq {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Message {
    pub id: Id,
    pub channel_id: Id,
    pub guild_id: Id,
    pub author: User,
    pub content: String,
    /// Unix ms.
    pub created_at: i64,
    /// A mensagem foi editada depois de enviada.
    #[serde(default)]
    pub edited: bool,
    /// O primeiro anexo (o app 0.7.2 só conhece este campo).
    #[serde(default)]
    pub attachment: Option<Attachment>,
    /// Todos os anexos da mensagem, na ordem do envio (inclui o primeiro).
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// Mensagem que esta responde (com um resumo, para mostrar a citação).
    #[serde(default)]
    pub reply_to: Option<ReplyRef>,
    /// Reações, agrupadas por emoji (na ordem em que surgiram).
    #[serde(default)]
    pub reactions: Vec<ReactionGroup>,
    /// Mensagem fixada no canal.
    #[serde(default)]
    pub pinned: bool,
}

/// Texto curto da citação: uma linha só; sem texto, o nome do anexo.
pub fn reply_snippet(content: &str, file: Option<&str>) -> String {
    if content.trim().is_empty() {
        return file.map(|f| format!("📎 {f}")).unwrap_or_default();
    }
    let one_line = content.split_whitespace().collect::<Vec<_>>().join(" ");
    if one_line.chars().count() > 120 {
        format!("{}…", one_line.chars().take(120).collect::<String>())
    } else {
        one_line
    }
}

/// Resumo da mensagem respondida. `missing` = a original foi apagada.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReplyRef {
    pub id: Id,
    /// A original foi editada depois de enviada.
    #[serde(default)]
    pub edited: bool,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub author_name: String,
    /// Primeiros caracteres do texto (ou o nome do anexo).
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub missing: bool,
}

/// Quem reagiu com um emoji.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReactionGroup {
    pub emoji: String,
    pub users: Vec<Id>,
}

/// Corpo de POST /channels/{id}/messages/{id}/reactions (reage; repetir tira a reação).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReactReq {
    pub emoji: String,
}

impl Message {
    /// Guarda os anexos nos dois campos (`attachment` = o primeiro).
    pub fn set_attachments(&mut self, list: Vec<Attachment>) {
        self.attachment = list.first().cloned();
        self.attachments = list;
    }

    /// Todos os anexos, inclusive de mensagens vindas de um servidor antigo (só `attachment`).
    pub fn all_attachments(&self) -> Vec<Attachment> {
        if self.attachments.is_empty() { self.attachment.iter().cloned().collect() } else { self.attachments.clone() }
    }
}

/// Corpo de PATCH /channels/{id}/messages/{id}.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EditMessageReq {
    pub content: String,
}

/// Quem pode ver/entrar num canal ou categoria: um cargo (`kind = "role"`, ids 1-3 = cargos base)
/// ou uma pessoa (`kind = "user"`). Lista vazia = todo mundo.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessRef {
    pub kind: String,
    pub id: Id,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessList {
    pub subjects: Vec<AccessRef>,
}

// ---------- REST ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegisterReq {
    pub username: String,
    pub password: String,
    /// Código de convite (obrigatório: contas só por convite).
    pub invite: String,
    /// E-mail da conta (obrigatório; único). Convite único exige o e-mail dele.
    #[serde(default)]
    pub email: String,
    /// Manter logado por 30 dias (sem o campo = sim, como os clientes antigos).
    #[serde(default = "default_remember")]
    pub remember: bool,
    /// O app entende a verificação em duas etapas (os antigos não mandam este campo).
    #[serde(default)]
    pub two_factor: bool,
}

fn default_remember() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LoginReq {
    pub username: String,
    pub password: String,
    /// Manter logado por 30 dias (sem o campo = sim, como os clientes antigos).
    #[serde(default = "default_remember")]
    pub remember: bool,
    /// O app entende a verificação em duas etapas (os antigos não mandam este campo).
    #[serde(default)]
    pub two_factor: bool,
}

/// Resposta de login, cadastro e 2ª etapa. Ou vem `token` + `user` (entrou), ou vem `ticket`
/// com `mfa_required` (pedir o código) ou `mfa_setup_required` (ativar o 2FA antes de entrar).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AuthResp {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user: Option<User>,
    #[serde(default)]
    pub mfa_required: bool,
    #[serde(default)]
    pub mfa_setup_required: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ticket: Option<String>,
    /// A senha foi redefinida por um dono: o app só libera depois de trocar.
    #[serde(default)]
    pub must_change_password: bool,
    /// Só ao ativar o 2FA durante o login: aparecem uma única vez.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recovery_codes: Vec<String>,
    /// A conta tem chave de segurança: a 2ª etapa pode ser feita com ela (PIN, Face ID...).
    #[serde(default)]
    pub passkey: bool,
}

// ---------- chaves de segurança (WebAuthn) ----------

/// Uma chave cadastrada, como aparece na página Segurança.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyInfo {
    pub id: Id,
    pub name: String,
    /// "pc" (Windows Hello) ou "phone" (iPhone, Face ID).
    pub kind: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_used: Option<i64>,
}

/// O que o app precisa para pedir a chave ao Windows. Tudo em base64url.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyBegin {
    pub challenge: String,
    pub rp_id: String,
    #[serde(default)]
    pub user_id: String,
    #[serde(default)]
    pub user_name: String,
    /// Cadastro: chaves já cadastradas (não repetir). Login: as que podem entrar.
    #[serde(default)]
    pub credentials: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyFinishReq {
    pub challenge: String,
    pub client_data_json: String,
    pub attestation_object: String,
    pub name: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PasskeyLoginReq {
    pub ticket: String,
    pub credential_id: String,
    pub client_data_json: String,
    pub authenticator_data: String,
    pub signature: String,
}

// ---------- verificação em duas etapas ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MfaTicketReq {
    pub ticket: String,
}

/// 2ª etapa do login: `code` é o código de 6 dígitos ou um código de recuperação.
/// Também confirma a ativação feita durante o login.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MfaCodeReq {
    pub ticket: String,
    pub code: String,
}

/// Chave nova, ainda não ativada.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MfaSetupResp {
    /// Chave em texto (base32), para digitar no celular.
    pub secret: String,
    /// Endereço `otpauth://` que vira o QR code.
    pub otpauth_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CodeReq {
    pub code: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RecoveryCodesResp {
    pub recovery_codes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisableTwoFactorReq {
    pub password: String,
    pub code: String,
}

/// Cabeçalho em que o app diz o nome do aparelho (aparece só para a própria pessoa).
pub const DEVICE_HEADER: &str = "x-novinho-device";

/// Um aparelho conectado na conta de quem pede (`GET /me/sessions`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionInfo {
    pub id: Id,
    /// Vazio = ainda não se sabe (sessão antiga ou app antigo).
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub ip: String,
    pub created_at: i64,
    #[serde(default)]
    pub last_seen: Option<i64>,
    /// Entrou com "manter conectado".
    pub remember: bool,
    /// É o aparelho de onde veio o pedido.
    pub current: bool,
}

/// `GET /me`: a conta e a situação de segurança dela.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MeResp {
    #[serde(flatten)]
    pub user: User,
    #[serde(default)]
    pub two_factor_enabled: bool,
    #[serde(default)]
    pub two_factor_required: bool,
    #[serde(default)]
    pub must_change_password: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RenameGuildReq {
    pub name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateChannelReq {
    pub name: String,
    pub kind: ChannelKind,
    #[serde(default)]
    pub category_id: Option<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SendMessageReq {
    pub content: String,
    /// Responder a esta mensagem (do mesmo canal).
    #[serde(default)]
    pub reply_to: Option<Id>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CreateInviteReq {
    /// Quantos usos (padrão 1). Ignorado em convite único (sempre 1).
    pub uses: Option<i32>,
    /// Convite de conta único: só serve para este e-mail.
    #[serde(default)]
    pub email: Option<String>,
    /// Validade em dias do convite único (1..=365, padrão 7).
    #[serde(default)]
    pub days: Option<i32>,
    /// Mandar o convite por e-mail (precisa de SMTP).
    #[serde(default)]
    pub send: bool,
    /// Convite temporário: a conta criada por ele é apagada depois de tantas horas (1..=24).
    #[serde(default)]
    pub account_hours: Option<i32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SetRoleReq {
    pub role: Role,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateMeReq {
    pub display_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChangePasswordReq {
    pub current: String,
    pub new: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeleteMeReq {
    pub password: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteResp {
    pub code: String,
    /// true se o e-mail foi enviado.
    #[serde(default)]
    pub emailed: bool,
}

/// Cadastro em 2 etapas (navegador): a etapa 1 só confere o código, sem gastar o convite.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InviteCheckReq {
    pub code: String,
}

/// O que a página/tela de convite mostra (público, sem login).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InvitePreview {
    pub server_name: String,
    /// Convite único: e-mail ao qual ele está preso.
    #[serde(default)]
    pub email: Option<String>,
    /// Nome de quem criou o convite (vazio se a conta não existe mais).
    #[serde(default)]
    pub inviter: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VoiceTokenResp {
    /// wss://rtc.novinho.caduu.com.br
    pub url: String,
    pub token: String,
    /// Mudo de moderador (microfone / fone) que continua valendo: quem volta para a call já entra mudo.
    #[serde(default)]
    pub forced_mic: bool,
    #[serde(default)]
    pub forced_deaf: bool,
}

/// Contagens do painel admin.
/// Uma rotina automática do servidor e quando deu certo pela última vez.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RoutineStat {
    pub name: String,
    pub desc: String,
    pub every: String,
    /// Última vez que deu certo (ms); 0 = ainda não rodou.
    pub last_ms: i64,
    pub detail: String,
    pub ok: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TableStat {
    pub name: String,
    pub rows: i64,
    pub bytes: i64,
}

/// Aba "Saúde do Sistema".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemHealth {
    pub version: String,
    /// Segundos desde que o servidor ligou.
    pub uptime_s: i64,
    pub routines: Vec<RoutineStat>,
    /// Texto sobre o backup fora da hospedagem e se está em dia.
    pub backup: String,
    pub backup_ok: bool,
    pub db_bytes: i64,
    pub db_tables: i64,
    pub tables: Vec<TableStat>,
    /// Esta pessoa recebe os avisos do sistema por e-mail?
    pub notify_me: bool,
    /// O servidor consegue mandar e-mail?
    pub smtp: bool,
}

impl SystemHealth {
    /// O aviso do backup em poucas palavras, para o bloco da Visão geral ("baixado hoje", "baixado há 3 dias").
    pub fn backup_short(&self) -> String {
        let first = self.backup.split(['.', ':']).next().unwrap_or_default();
        if first.starts_with("Nenhum backup") {
            return "nenhum baixado ainda".into();
        }
        let short = first.strip_prefix("Último backup ").unwrap_or(first);
        let one = short.contains(" 1 dia(s)");
        short.replace("dia(s)", if one { "dia" } else { "dias" })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Overview {
    pub users: i64,
    pub channels: i64,
    pub messages: i64,
    pub online: i64,
    /// Convites de conta ainda utilizáveis (a Visão geral mostra sem precisar da aba Convites).
    #[serde(default)]
    pub invites: i64,
}

/// Convite de conta ainda utilizável.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminInvite {
    pub code: String,
    pub created_by_name: String,
    /// Usuário de quem criou (`None` se a conta já não existe): abre o perfil ao clicar.
    #[serde(default)]
    pub created_by_username: Option<String>,
    pub uses_left: i32,
    /// Total de usos quando foi criado (0 = desconhecido).
    #[serde(default)]
    pub max_uses: i32,
    pub created_at: i64,
    /// Convite único: e-mail do destinatário (`None` = universal).
    #[serde(default)]
    pub email: Option<String>,
    /// Unix ms; `None` = não expira.
    #[serde(default)]
    pub expires_at: Option<i64>,
    /// Convite temporário: horas de vida da conta criada.
    #[serde(default)]
    pub account_hours: Option<i32>,
    /// Quem criou conta com ele.
    #[serde(default)]
    pub used_by: Vec<InviteUse>,
    #[serde(default)]
    pub revoked_by: Option<String>,
    #[serde(default)]
    pub revoked_at: Option<i64>,
}

/// Uma conta criada por um convite.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct InviteUse {
    pub username: String,
    /// Apelido atual (o nome de usuário, se a conta já não existe).
    pub name: String,
    pub at: i64,
}

/// Posso usar o acesso remoto?
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteAccess {
    pub allowed: bool,
}

/// Pedir para controlar o PC de alguém da mesma call.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteRequestReq {
    pub username: String,
}

/// Senha de 4 números: nasce no "Permitir" e é digitada por quem pediu.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemotePin {
    pub pin: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteConnectResp {
    pub session: Id,
    pub host_name: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RemoteAnswerReq {
    pub allow: bool,
}

/// Sala de quem controla.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RemoteAnswerResp {
    pub url: String,
    pub token: String,
}

/// Aba Atividade de uma conta, no painel admin.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserActivity {
    pub created_at: i64,
    pub last_online: Option<i64>,
    pub online: bool,
    pub messages: i64,
    pub files: i64,
    pub file_bytes: i64,
    pub call_seconds: i64,
    /// Só quem pode convidar tem a parte de convites.
    pub can_invite: bool,
    pub invited: Vec<InviteUse>,
    pub invited_by: Option<String>,
    pub sessions: i64,
    pub two_factor: bool,
    /// Acesso remoto: liberado, e se não dá para mudar (a conta é de um dono).
    pub remote_allowed: bool,
    pub remote_locked: bool,
    /// Por onde entrou por último: "mobile" (site no celular), "pc" (site no computador),
    /// "web" (navegador sem identificar), "app" (app de PC) ou "" (sem registro).
    #[serde(default)]
    pub last_platform: String,
}

/// Nome de aparelho que o site manda no cabeçalho `DEVICE_HEADER`.
pub const WEB_DEVICE_MOBILE: &str = "Navegador no celular";
pub const WEB_DEVICE_PC: &str = "Navegador no computador";
pub const WEB_DEVICE: &str = "Navegador";

/// Conta como o painel admin vê (inclui e-mail).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminUser {
    pub user: User,
    pub email: Option<String>,
    /// Ids dos cargos personalizados da conta.
    #[serde(default)]
    pub roles: Vec<Id>,
    #[serde(default)]
    pub disabled: bool,
    /// A conta usa verificação em duas etapas.
    #[serde(default)]
    pub two_factor: bool,
    /// Descrição do perfil.
    #[serde(default)]
    pub bio: String,
    /// Quando a conta foi criada (ms desde 1970).
    #[serde(default)]
    pub created_at: i64,
    /// Último login (ms); `None` = nunca entrou.
    #[serde(default)]
    pub last_seen: Option<i64>,
    /// Quantos dispositivos estão conectados agora (sessões abertas).
    #[serde(default)]
    pub sessions: i64,
    /// Mensagens enviadas.
    #[serde(default)]
    pub messages: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AdminUpdateUserReq {
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub email: Option<String>,
    /// Apelido (nome de exibição).
    #[serde(default)]
    pub display_name: Option<String>,
    /// Descrição; vazia apaga.
    #[serde(default)]
    pub bio: Option<String>,
}

/// Preferência de avisos por e-mail (`GET`/`PUT /me/notifications`). `smtp`: o servidor envia e-mail?
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotifyPrefs {
    pub email: bool,
    #[serde(default)]
    pub smtp: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmailResp {

    pub email: Option<String>,
}

/// O que o servidor oferece (público): hoje, só se há SMTP.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuthConfig {
    pub smtp: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ForgotReq {
    pub email: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResetReq {
    pub token: String,
    pub password: String,
}

/// Linha do registro de auditoria (painel admin).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AuditEntry {
    pub id: Id,
    /// Unix ms.
    pub ts: i64,
    pub actor_name: String,
    pub action: String,
    pub target: String,
    pub detail: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ErrorResp {
    pub error: String,
}

// ---------- Gateway (servidor → cliente) ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "t", content = "d")]
pub enum Event {
    /// `online`: ids online entre os membros dos servidores do usuário.
    Ready { user: User, guilds: Vec<Guild>, online: Vec<Id> },
    MessageCreate(Message),
    /// Alguém está escrevendo neste canal (ou conversa direta).
    Typing { channel_id: Id, user: User },
    MessageDelete { guild_id: Id, channel_id: Id, message_id: Id },
    /// Mensagem editada (já vem com `edited = true`).
    MessageUpdate(Message),
    /// Reações ou fixação de uma mensagem mudaram.
    MessageMeta { guild_id: Id, channel_id: Id, message_id: Id, reactions: Vec<ReactionGroup>, pinned: bool },
    /// Foto ou banner de alguém mudou: os clientes descartam o cache dessa imagem.
    ProfileUpdate { user_id: Id },
    /// Alguém trocou o nome de exibição (ou o @): os clientes trocam em tudo na hora
    /// (membros, mensagens, conversas diretas, call e perfil aberto).
    UserRenamed { user: User },
    MemberJoin { guild_id: Id, user: User },
    GuildUpdate(Guild),
    ChannelCreate(Channel),
    ChannelUpdate(Channel),
    ChannelDelete { guild_id: Id, channel_id: Id },
    /// Canais/categorias mudaram de lugar ou foram removidos: recarregar a lista.
    LayoutChanged { guild_id: Id },
    /// Cargos ou permissões de alguém mudaram: recarregar permissões, membros e cargos.
    RolesChanged { guild_id: Id },
    /// Um moderador te tirou da call (`None`) ou te levou para outro canal de voz.
    VoiceForce { channel_id: Option<Id> },
    /// Um moderador mutou/desmutou seu microfone e/ou fone (vale para todos na call).
    VoiceMuteForce { mic: bool, deaf: bool },
    /// A sessão foi encerrada pelo servidor (conta desativada): o cliente deve deslogar.
    SessionEnded,
    /// A lista de conversas diretas mudou (bloqueio, fixado, reset, conta): recarregar.
    DmChanged,
    /// Alguém digitou o meu ID e senha e quer controlar este PC (só vale no PC que gerou `code`).
    RemoteRequest { session: Id, from_name: String },
    /// Resposta ao meu pedido de controle; aceito, vem a sala onde os dois se encontram.
    RemoteAnswer { session: Id, accepted: bool, url: String, token: String },
    RemoteEnded { session: Id },
    /// Permitiu: quem pediu digita a senha.
    RemotePinWanted { session: Id },
    /// O dono liberou ou bloqueou o meu acesso remoto.
    RemoteAccessChanged,
    CategoryCreate(Category),
    /// `platform` igual ao de `MemberInfo` (clientes antigos ignoram o campo).
    PresenceUpdate {
        user_id: Id,
        online: bool,
        #[serde(default)]
        platform: String,
    },
    /// `channel_id: None` = saiu da voz.
    VoiceUpdate {
        guild_id: Id,
        channel_id: Option<Id>,
        user: User,
        #[serde(default)]
        status: VoiceStatus,
    },
}

/// Uma pessoa na lista de conversas diretas.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DmDto {
    pub user: User,
    /// Canal escondido da conversa; vazio = ainda não existe ou não pode abrir.
    #[serde(default)]
    pub channel_id: Option<Id>,
    #[serde(default)]
    pub last_message_id: Option<Id>,
    #[serde(default)]
    pub last_at: Option<i64>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub blocked_by_me: bool,
    #[serde(default)]
    pub blocked_me: bool,
    #[serde(default)]
    pub disabled: bool,
    /// Um administrador zerou esta conversa.
    #[serde(default)]
    pub reset: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DmHome {
    pub items: Vec<DmDto>,
    /// Quem pode receber mensagem direta minha (para mostrar o botão no perfil).
    pub people: Vec<Id>,
    /// Quem eu bloqueei (tenha conversa ou não).
    #[serde(default)]
    pub blocked: Vec<Id>,
}

/// Quem aparece na lista do "+" (conta ativa e chat liberado): nome e foto.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DmPerson {
    pub user: User,
    /// Tem foto de perfil (`GET /users/{id}/avatar`).
    #[serde(default)]
    pub has_avatar: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DmOpenResp {
    pub channel_id: Id,
}

/// Mensagem direta de uma pessoa, na aba DM do painel.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct DmAccess {
    /// 0 segue o cargo, 1 liberada, 2 bloqueada.
    pub mode: i16,
    /// Pode usar agora.
    pub allowed: bool,
    /// Quem está olhando não pode mudar (é a própria conta, ou o Dono supremo).
    pub locked: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DmAccessReq {
    pub mode: i16,
}

/// Linha da aba DM de um membro, no painel.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DmAdminRow {
    pub user: User,
    pub pinned: bool,
    /// O membro bloqueou esta pessoa.
    pub blocked: bool,
    pub blocked_by_other: bool,
    pub disabled: bool,
}

/// Print anexado a um pedido de melhoria (os bytes vêm de `GET /admin/improvement-files/{id}`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementFile {
    pub id: Id,
    pub name: String,
    pub mime: String,
    pub size: i64,
}

/// Pedido de melhoria do próprio Novinho (caderno do painel admin, em lotes).
/// `kind`: bug | novo | visual | melhoria. `batch` nulo = lote aberto.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Improvement {
    pub id: Id,
    pub body: String,
    pub kind: String,
    #[serde(default)]
    pub area: Option<String>,
    #[serde(default)]
    pub batch: Option<i32>,
    #[serde(default)]
    pub sent_at: Option<i64>,
    pub author: String,
    #[serde(default)]
    pub files: Vec<ImprovementFile>,
    /// Prints que saíram quando o lote foi concluído.
    #[serde(default)]
    pub removed_prints: i32,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementsList {
    pub items: Vec<Improvement>,
    pub next_batch: i32,
    pub areas: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementReq {
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub area: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImprovementUpdateReq {
    #[serde(default)]
    pub body: Option<String>,
    #[serde(default)]
    pub kind: Option<String>,
    #[serde(default)]
    pub area: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CloseBatchResp {
    pub batch: i32,
    pub count: i64,
}

#[cfg(test)]
mod backup_short_tests {
    use super::*;

    fn short(backup: &str) -> String {
        let h: SystemHealth = serde_json::from_value(serde_json::json!({
            "version": "0.9.6", "uptime_s": 0, "routines": [], "backup": backup, "backup_ok": true,
            "db_bytes": 0, "db_tables": 0, "tables": [], "notify_me": false, "smtp": false
        }))
        .unwrap();
        h.backup_short()
    }

    #[test]
    fn backup_text_gets_short() {
        assert_eq!(short("Último backup baixado hoje. Guarde o arquivo fora da hospedagem."), "baixado hoje");
        assert_eq!(short("Último backup baixado há 1 dia(s). Não há cópia automática: baixe um novo de vez em quando."), "baixado há 1 dia");
        assert_eq!(short("Último backup baixado há 21 dia(s). Não há cópia automática."), "baixado há 21 dias");
        assert_eq!(short("Nenhum backup baixado ainda e não há cópia automática. Se a hospedagem perder o disco…"), "nenhum baixado ainda");
    }
}

#[cfg(test)]
mod tab_perm_tests {
    use super::*;

    #[test]
    fn tab_perms_map_to_panel_tabs() {
        assert_eq!(Perm::tab(0), Some(Perm::AdminTabOverview));
        assert_eq!(Perm::tab(6), Some(Perm::AdminTabImprove));
        assert_eq!(Perm::tab(7), Some(Perm::AdminTabGallery));
        assert_eq!(Perm::tab(8), Some(Perm::AdminTabTrash));
        assert_eq!(Perm::tab(9), Some(Perm::AdminTabHealth));
        assert_eq!(Perm::tab(10), None);
        for p in [Perm::AdminTabGallery, Perm::AdminTabTrash, Perm::AdminTabHealth, Perm::IgnoreLimits] {
            assert!(!Perm::base(Role::Admin).contains(&p) && Perm::base(Role::Owner).contains(&p));
        }
        assert!(!Perm::AdminPanel.is_tab());
        assert_eq!((0..10).filter_map(Perm::tab).count(), 10);
        for p in Perm::ALL {
            assert_eq!(Perm::parse(p.as_str()), Some(p));
        }
    }

    #[test]
    fn two_factor_is_not_forced_on_admins_by_default() {
        assert!(Perm::base(Role::Owner).contains(&Perm::RequireTwoFactor));
        assert!(!Perm::base(Role::Admin).contains(&Perm::RequireTwoFactor));
        assert!(!Perm::base(Role::Member).contains(&Perm::RequireTwoFactor));
    }

    #[test]
    fn me_keeps_the_old_user_fields_at_the_top() {
        let me = MeResp {
            user: User { id: 1, username: "a".into(), display_name: "A".into(), role: Role::Member, avatar: None },
            two_factor_enabled: true,
            two_factor_required: false,
            must_change_password: false,
        };
        let u: User = serde_json::from_str(&serde_json::to_string(&me).unwrap()).unwrap();
        assert_eq!(u.username, "a");
    }

    #[test]
    fn login_without_remember_field_defaults_to_remember() {
        let r: LoginReq = serde_json::from_str(r#"{"username":"a","password":"b"}"#).unwrap();
        assert!(r.remember);
        assert!(!r.two_factor, "app antigo não diz que entende 2FA");
    }

    fn na_call(id: Id, since: i64) -> VoiceState {
        VoiceState {
            channel_id: 5,
            user: User { id, username: String::new(), display_name: String::new(), role: Role::Member, avatar: None },
            forced_mic: false,
            forced_deaf: false,
            status: Default::default(),
            since,
        }
    }

    /// Mudei o 2 (eu = 1) com nós dois na call; depois confere com as estadias `agora`.
    fn ainda_mudo(agora: (i64, i64)) -> bool {
        let muted = ["2".to_string()];
        let mut marks = MuteMarks::new();
        assert!(drop_old_mutes(&muted, &mut marks, &[na_call(1, 100), na_call(2, 200)], 1).is_empty());
        let gone = drop_old_mutes(&muted, &mut marks, &[na_call(1, agora.0), na_call(2, agora.1)], 1);
        assert_eq!(gone.is_empty(), marks.contains_key("2"));
        gone.is_empty()
    }

    #[test]
    fn mudo_so_para_mim_acaba_quando_um_dos_dois_comeca_outra_estadia() {
        assert!(ainda_mudo((100, 200)));
        assert!(!ainda_mudo((900, 200)), "eu fiquei mais de 5 minutos fora");
        assert!(!ainda_mudo((100, 900)), "a pessoa ficou mais de 5 minutos fora");
    }

    #[test]
    fn mudo_so_para_mim_continua_quando_o_servidor_nao_sabe_a_estadia() {
        assert!(ainda_mudo((0, 0)));
    }

    #[test]
    fn mudo_so_para_mim_espera_os_dois_estarem_na_call() {
        let muted = ["2".to_string()];
        let mut marks = MuteMarks::from([("2".to_string(), (100, 200))]);
        assert!(drop_old_mutes(&muted, &mut marks, &[na_call(1, 900)], 1).is_empty());
        assert!(drop_old_mutes(&muted, &mut marks, &[na_call(2, 900)], 1).is_empty());
        assert_eq!(marks["2"], (100, 200));
        assert_eq!(drop_old_mutes(&muted, &mut marks, &[na_call(1, 900), na_call(2, 200)], 1), ["2"]);
    }

    #[test]
    fn quem_nao_esta_mais_mudo_nao_deixa_marca() {
        let mut marks = MuteMarks::from([("2".to_string(), (100, 200))]);
        assert!(drop_old_mutes(&[], &mut marks, &[], 1).is_empty());
        assert!(marks.is_empty());
    }

    #[test]
    fn respostas_de_voz_de_um_servidor_antigo_continuam_lidas() {
        let t: VoiceTokenResp = serde_json::from_str(r#"{"url":"u","token":"t"}"#).unwrap();
        assert!(!t.forced_mic && !t.forced_deaf);
    }
}
