//! Lógica de apresentação pura (sem UI): iniciais, cor de avatar, agrupamento de membros.

use novinho_proto::{MemberInfo, Perm, Role, RoleDef};

/// Primeira letra de cada um dos 2 primeiros nomes, em maiúsculas. Vazio → "?".
pub fn initials(display_name: &str) -> String {
    let s: String = display_name
        .split_whitespace()
        .take(2)
        .filter_map(|w| w.chars().next())
        .flat_map(|c| c.to_uppercase())
        .collect();
    if s.is_empty() { "?".into() } else { s }
}

const PALETTE: [u32; 8] = [
    0x5865f2, 0x3ba55d, 0xeb459e, 0xfaa81a, 0xed4245, 0x1abc9c, 0x9b59b6, 0xe67e22,
];

/// Cor RGB determinística do avatar a partir do id do usuário.
pub fn avatar_color(user_id: i64) -> u32 {
    // Hash multiplicativo: os bits baixos de um snowflake quase não variam entre ids.
    let h = (user_id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    PALETTE[(h >> 61) as usize] // 3 bits altos -> 0..8, igual ao tamanho da paleta
}

#[derive(Debug, Clone)]
pub struct MemberGroup {
    pub title: String,
    pub members: Vec<MemberInfo>,
}

/// Cargos padrão (antes de baixar a lista do servidor): Dono, Admin e Membro.
fn default_roles() -> Vec<RoleDef> {
    let mk = |id, name: &str, color: &str, base: &str, position| RoleDef {
        id,
        name: name.into(),
        color: color.into(),
        perms: vec![],
        members: 0,
        base: base.into(),
        position,
        separate: true,
        mentionable: false,
        is_default: id == 3,
    };
    vec![
        mk(1, "Dono", "#f0b232", "owner", 0),
        mk(2, "Admin", "#8b5cf6", "admin", 1),
        mk(3, "Membro", "#94a3b8", "member", 1_000_000),
    ]
}

/// Id do cargo base de uma conta (1 Dono, 2 Admin, 3 Membro).
pub fn base_role_id(r: Role) -> i64 {
    match r {
        Role::Owner => 1,
        Role::Admin => 2,
        Role::Member => 3,
    }
}

/// Ids dos cargos da pessoa, como o servidor mandou. Pode ser vazio: Membro não é obrigatório e o
/// Dono supremo pode ficar sem o cargo Dono (o campo `role` dele continua Dono).
fn role_ids(m: &MemberInfo) -> Vec<i64> {
    m.roles.clone()
}

/// O cargo mais alto da pessoa (menor posição); com `only_separate`, só entre os que têm grupo próprio.
fn top_role<'a>(ids: &[i64], roles: &'a [RoleDef], only_separate: bool) -> Option<&'a RoleDef> {
    roles.iter().filter(|r| ids.contains(&r.id) && (!only_separate || r.separate)).min_by_key(|r| (r.position, r.id))
}

/// Cor do nome da pessoa: a do cargo mais alto que ela tem (`None` = usar a do cargo base).
pub fn name_color_hex(ids: &[i64], roles: &[RoleDef]) -> Option<String> {
    top_role(ids, roles, false).map(|r| r.color.clone())
}

/// Grupos da lista de membros: um por cargo "separado" (do mais alto ao mais baixo), só com quem
/// está online e cujo cargo separado mais alto é aquele; todos os offline vão juntos no fim.
/// Em cada grupo: online primeiro, depois A-Z sem caixa.
pub fn group_members(mut members: Vec<MemberInfo>, roles: &[RoleDef]) -> Vec<MemberGroup> {
    members.sort_by(|a, b| {
        b.online
            .cmp(&a.online)
            .then_with(|| a.user.display_name.to_lowercase().cmp(&b.user.display_name.to_lowercase()))
    });
    let defaults;
    let roles = if roles.is_empty() {
        defaults = default_roles();
        &defaults[..]
    } else {
        roles
    };
    let title_of = |r: &RoleDef| match (r.base.as_str(), r.name.as_str()) {
        ("member", "Membro") => "MEMBROS".to_string(),
        _ => r.name.to_uppercase(),
    };
    let mut order: Vec<&RoleDef> = roles.iter().filter(|r| r.separate || r.base == "member").collect();
    order.sort_by_key(|r| (r.position, r.id));
    let mut groups: Vec<MemberGroup> = order
        .into_iter()
        .filter_map(|role| {
            let ms: Vec<MemberInfo> = members
                .iter()
                .filter(|m| m.online)
                .filter(|m| {
                    let ids = role_ids(m);
                    // sem nenhum cargo separado, cai no Membro (base)
                    top_role(&ids, roles, true).map(|t| t.id).unwrap_or(3) == role.id
                })
                .cloned()
                .collect();
            (!ms.is_empty()).then(|| MemberGroup { title: title_of(role), members: ms })
        })
        .collect();
    let off: Vec<MemberInfo> = members.iter().filter(|m| !m.online).cloned().collect();
    if !off.is_empty() {
        groups.push(MemberGroup { title: OFFLINE_TITLE.into(), members: off });
    }
    groups
}

/// Título do grupo dos que estão offline (a interface o reconhece por este texto).
pub const OFFLINE_TITLE: &str = "OFFLINE";

/// Texto bonito de uma linha do log (só visual): (frase, detalhe). A ação crua continua no banco.
pub fn describe_log(action: &str, target: &str, detail: &str) -> (String, String) {
    let role = |k: &str| match k {
        "owner" => "Dono".to_string(),
        "admin" => "Admin".to_string(),
        "member" => "Membro".to_string(),
        o => o.to_string(),
    };
    let perms = |d: &str| {
        if matches!(d, "" | "owner" | "admin" | "member") {
            String::new()
        } else if d.contains(' ') {
            d.to_string() // já é um resumo em texto
        } else {
            match d.split(',').filter(|p| !p.is_empty()).count() {
                0 => "sem permissões".into(),
                1 => "1 permissão".into(),
                n => format!("{n} permissões"),
            }
        }
    };
    let t = target;
    // o detalhe guarda tudo; a tabela mostra só a 1ª linha (o resto está em "Ver mais")
    let detail = detail.lines().next().unwrap_or_default();
    let d = detail.to_string();
    match action {

        "password_reset_request" => (format!("Pediu redefinição de senha ({t})"), d),
        "password_reset" => (format!("Redefiniu a senha de {t}"), d),
        "invite_use" => (format!("Usou o convite {t}"), d),
        "register" => (format!("Criou a conta {t}"), role(detail)),
        "login_fail" => (format!("Falhou ao entrar como {t}"), d),
        "login_ok" => (format!("Entrou como {t}"), d),
        "user_update" => (format!("Editou a conta de {t}"), d),
        "backup_export" => ("Baixou o backup do sistema".to_string(), String::new()),
        "backup_import" => (format!("{t} restaurou um backup do sistema"), String::new()),
        "user_delete" => (format!("Excluiu a conta de {t}"), role(detail)),
        "user_disable" => (format!("Desativou a conta de {t}"), d),
        "user_enable" => (format!("Reativou a conta de {t}"), d),
        "invite_create" => (format!("Criou o convite {t}"), d),
        "invite_revoke" => (format!("Revogou o convite {t}"), d),
        "role_change" => (format!("Mudou o cargo de {t}"), role(detail)),
        "role_create" => (format!("Criou o cargo {t}"), perms(detail)),
        "role_update" => (format!("Editou o cargo {t}"), perms(detail)),
        "role_delete" => (format!("Excluiu o cargo {t}"), d),
        "role_reorder" => ("Mudou a ordem dos cargos".into(), d),
        "role_default" => ("Mudou o cargo padrão".into(), d),
        "session_end" => ("Encerrou um aparelho conectado da própria conta".into(), String::new()),
        "session_end_others" => ("Encerrou os outros aparelhos da própria conta".into(), d),
        "role_assign" => (format!("Deu o cargo {detail} a {t}"), String::new()),
        "role_unassign" => (format!("Tirou o cargo {detail} de {t}"), String::new()),
        "guild_rename" => (format!("Renomeou o servidor para {t}"), d),
        "channel_create" => (format!("Criou o canal {t}"), String::new()),
        "channel_update" => (format!("Editou o canal {t}"), d),
        "channel_delete" => (format!("Excluiu o canal {t}"), d),
        "category_delete" => (format!("Excluiu a categoria {t}"), d),
        "access_update" => (format!("Mudou quem acessa {t}"), d),
        "voice_join" => (format!("Entrou na call {t}"), d),
        "voice_leave" => (format!("Saiu da call {t}"), d),
        "voice_disconnect" => (format!("Desconectou {t} da call"), d),
        "voice_move" => (format!("Moveu {t} para outra call"), d),
        "voice_mute" => (format!("Mudou o áudio de {t}"), d),
        "me_update" => ("Editou o próprio perfil".into(), d),
        "password_change" => ("Alterou a própria senha".into(), d),
        "two_factor_enable" => ("Ativou a verificação em duas etapas".into(), d),
        "two_factor_disable" => ("Desativou a verificação em duas etapas".into(), d),
        "password_admin_reset" => (format!("Resetou a senha de {t}"), d),
        "two_factor_admin_reset" => (format!("Resetou o 2FA de {t}"), d),
        "channel_move" => (format!("Moveu o canal {t}"), d),
        "category_create" => (format!("Criou a categoria {t}"), d),
        "category_update" => (format!("Renomeou a categoria {t}"), d),
        "category_move" => (format!("Moveu a categoria {t}"), d),

        "message_edit" => (format!("Editou uma mensagem em {t}"), d),
        "dm_access" => (format!("Mudou o acesso à DM de {t}"), d),
        "dm_block" => (format!("Bloqueou uma DM de {t}"), d),
        "dm_unblock" => (format!("Desbloqueou uma DM de {t}"), d),
        "dm_pin" => (format!("Fixou uma DM de {t}"), d),
        "dm_unpin" => (format!("Desafixou uma DM de {t}"), d),
        "dm_reset" => (format!("Zerou uma DM de {t}"), d),
        "message_delete" => (format!("Apagou uma mensagem em {t}"), d),
        "improvement_add" => ("Anotou uma melhoria".into(), d),
        "improvement_batch" => (format!("Fechou o lote {t}"), d),
        "improvement_delete" => ("Apagou uma melhoria".into(), d),
        "media_trash" => (format!("Moveu {t} para a Lixeira"), d),
        "media_restore" => (format!("Recuperou {t} da Lixeira"), d),
        "media_purge" => (format!("Apagou de vez {t}"), d),
        "media_purge_all" => ("Esvaziou a Lixeira".into(), d),
        "media_purge_all_fail" => ("Errou a senha ao esvaziar a Lixeira".into(), d),
        "remote_access" => (format!("Mudou o acesso remoto de {t}"), d),
        "passkey_add" => ("Adicionou uma chave de segurança".into(), d),
        "passkey_remove" => ("Removeu uma chave de segurança".into(), d),
        "remote_start" => ("Começou um acesso remoto".into(), d),
        "remote_end" => ("Encerrou um acesso remoto".into(), d),
        "message_pin" => (format!("Fixou uma mensagem em {t}"), d),
        "message_unpin" => (format!("Desafixou uma mensagem em {t}"), d),
        other => (if t.is_empty() { other.to_string() } else { format!("{other} {t}") }, d),
    }
}

/// Usuário citado como alvo da ação (vira link para o perfil no log). `None` se o alvo não é uma pessoa.
pub fn log_target_user(action: &str, target: &str) -> Option<String> {
    let t = target.trim().trim_start_matches('@');
    let is_user = matches!(
        action,
        "password_reset" | "user_update" | "user_disable" | "user_enable" | "role_change" | "role_assign" | "role_unassign"
            | "voice_disconnect" | "voice_move" | "voice_mute" | "password_admin_reset" | "two_factor_admin_reset" | "dm_access"
            | "remote_access" | "register" | "login_ok" | "login_fail"
    );
    (is_user && !t.is_empty() && !t.contains(' ')).then(|| t.to_string())
}

/// Texto completo de uma entrada para a janela "Ver mais". Entradas antigas de cargo guardavam só as
/// chaves das permissões (ou a chave do cargo base): viram texto legível, com o aviso do que falta.
pub fn full_detail(action: &str, detail: &str) -> String {
    let detail = detail.trim();
    if detail.is_empty() {
        return "Sem detalhes registrados para esta ação.".into();
    }
    if matches!(action, "role_create" | "role_update") {
        let keys: Vec<&str> = detail.split(',').collect();
        let labels: Vec<&str> = keys.iter().filter_map(|k| Perm::parse(k).map(Perm::label)).collect();
        if labels.len() == keys.len() {
            return format!(
                "Registro feito antes do detalhamento: não guardou como era antes.\n\nPermissões depois de salvar:\n• {}",
                labels.join("\n• ")
            );
        }
        if matches!(detail, "owner" | "admin" | "member") {
            return "Registro feito antes do detalhamento: não guardou o que mudou.".into();
        }
    }
    detail.to_string()
}


/// Todas as ações que aparecem nos logs (para a busca pelo nome que aparece na tela).
pub const LOG_ACTIONS: [&str; 68] = ["password_reset_request", "password_reset", "invite_use", "register", "login_fail", "login_ok", "user_update", "backup_export", "backup_import", "user_delete", "user_disable", "user_enable", "invite_create", "invite_revoke", "role_change", "role_create", "role_update", "role_delete", "role_reorder", "role_default", "session_end", "session_end_others", "role_assign", "role_unassign", "guild_rename", "channel_create", "channel_update", "channel_delete", "category_delete", "access_update", "voice_join", "voice_leave", "voice_disconnect", "voice_move", "voice_mute", "me_update", "password_change", "two_factor_enable", "two_factor_disable", "password_admin_reset", "two_factor_admin_reset", "channel_move", "category_create", "category_update", "category_move", "message_edit", "dm_access", "dm_block", "dm_unblock", "dm_pin", "dm_unpin", "dm_reset", "message_delete", "improvement_add", "improvement_batch", "improvement_delete", "media_trash", "media_restore", "media_purge", "media_purge_all", "media_purge_all_fail", "remote_access", "passkey_add", "passkey_remove", "remote_start", "remote_end", "message_pin", "message_unpin"];

/// Deixa o texto só com letras e números minúsculos, sem acento: "Eduardo.Teste" vira "eduardoteste".
pub fn search_key(s: &str) -> String {
    s.chars()
        .flat_map(|c| c.to_lowercase())
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            c => c,
        })
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

/// Busca de ação dos Logs: o que a pessoa digitou ("falha no login", "Login", "login_fail") vira a
/// lista de códigos que combinam, separados por vírgula. Cada palavra (de 3 letras ou mais) tem que
/// aparecer no nome que a tela mostra ou no código. Nada combina: devolve o texto como veio.
pub fn log_action_query(typed: &str) -> String {
    let words: Vec<String> = typed
        .split(|c: char| c.is_whitespace() || c == '_' || c == '-' || c == '.' || c == '/')
        .map(search_key)
        .filter(|w| w.len() >= 3)
        // tira a última vogal das palavras longas: "falha" acha "falhou"
        .map(|w| if w.len() > 4 && w.ends_with(['a', 'e', 'o']) { w[..w.len() - 1].to_string() } else { w })
        .collect();
    if words.is_empty() {
        return String::new();
    }
    let hits: Vec<&str> = LOG_ACTIONS
        .iter()
        .copied()
        .filter(|code| {
            let hay = format!("{} {}", search_key(&describe_log(code, "", "").0), search_key(code));
            words.iter().all(|w| hay.contains(w.as_str()))
        })
        .collect();
    if hits.is_empty() { typed.trim().to_string() } else { hits.join(",") }
}

#[cfg(test)]
mod tests {

    use super::*;
    use novinho_proto::User;

    fn m(id: i64, name: &str, role: Role, online: bool) -> MemberInfo {
        MemberInfo {
            user: User { id, username: name.to_lowercase(), display_name: name.into(), role, avatar: None },
            online,
            disabled: false,
            roles: vec![base_role_id(role)],
            joined_at: 0,
            platform: String::new(),
        }
    }

    #[test]
    fn busca_de_acao_pelo_nome_da_tela() {
        assert!(log_action_query("falha no login").split(',').any(|c| c == "login_fail"));
        assert!(log_action_query("Login").split(',').any(|c| c == "login_ok"));
        assert!(log_action_query("login_fail").split(',').any(|c| c == "login_fail"));
        assert_eq!(search_key("Eduardo teste"), search_key("eduardo.teste"));
    }

    #[test]
    fn initials_cases() {
        assert_eq!(initials("Eduardo Silva Souza"), "ES");
        assert_eq!(initials("bia"), "B");
        assert_eq!(initials("  ana   maria "), "AM");
        assert_eq!(initials("édson lima"), "ÉL");
        assert_eq!(initials(""), "?");
        assert_eq!(initials("   "), "?");
    }

    #[test]
    fn color_is_deterministic_and_varies() {
        assert_eq!(avatar_color(7), avatar_color(7));
        assert_ne!(avatar_color(1), avatar_color(2));
        assert_eq!(avatar_color(-3), avatar_color(-3)); // id negativo não pode entrar em pânico
    }

    #[test]
    fn color_varies_for_snowflake_like_ids() {
        // ids reais têm os 20 bits baixos (sequência) quase sempre zerados
        let colors: std::collections::HashSet<u32> =
            (1..=12i64).map(|k| avatar_color(k * 29_279_000_000_000_000 + (k << 20))).collect();
        assert!(colors.len() >= 4, "só {} cores distintas", colors.len());
    }

    #[test]
    fn online_by_role_then_one_offline_group() {
        let g = group_members(vec![
            m(1, "Zeca", Role::Owner, true),
            m(2, "Bia", Role::Admin, false),
            m(3, "carlos", Role::Member, false),
            m(4, "Ana", Role::Member, true),
            m(5, "bruno", Role::Member, true),
            m(6, "Dono Off", Role::Owner, false),
        ], &[]);
        let titles: Vec<_> = g.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles, ["DONO", "MEMBROS", "OFFLINE"]); // ADMIN sem ninguém online some
        let on: Vec<_> = g[1].members.iter().map(|x| x.user.display_name.as_str()).collect();
        assert_eq!(on, ["Ana", "bruno"]);
        let off: Vec<_> = g[2].members.iter().map(|x| x.user.display_name.as_str()).collect();
        assert_eq!(off, ["Bia", "carlos", "Dono Off"]); // A-Z, de qualquer cargo
    }

    fn role(id: i64, name: &str, pos: i32, separate: bool) -> RoleDef {
        RoleDef { id, name: name.into(), color: "#112233".into(), perms: vec![], members: 0, base: String::new(), position: pos, separate, mentionable: false, is_default: false }
    }

    #[test]
    fn extra_role_with_separate_makes_its_own_group_above_lower_roles() {
        let mut roles = default_roles();
        roles.push(role(500, "Bypass", 2, true)); // entre Admin e Membro
        roles.push(role(501, "Amigo", 3, false)); // não separa
        let mut bypass = m(1, "Eva", Role::Member, true);
        bypass.roles = vec![3, 500];
        let mut amigo = m(2, "Rui", Role::Member, true);
        amigo.roles = vec![3, 501];
        let mut adm = m(3, "Lia", Role::Admin, true);
        adm.roles = vec![2, 500]; // Admin está acima de Bypass: fica no grupo ADMIN
        let g = group_members(vec![bypass, amigo, adm], &roles);
        let titles: Vec<_> = g.iter().map(|x| x.title.as_str()).collect();
        assert_eq!(titles, ["ADMIN", "BYPASS", "MEMBROS"]);
        assert_eq!(g[1].members[0].user.display_name, "Eva");
        assert_eq!(g[2].members[0].user.display_name, "Rui"); // cargo sem "separar" não cria grupo
    }

    #[test]
    fn name_color_comes_from_highest_role() {
        let mut roles = default_roles();
        roles.push(role(500, "Bypass", 2, false));
        assert_eq!(name_color_hex(&[3, 500], &roles).as_deref(), Some("#112233"));
        assert_eq!(name_color_hex(&[3], &roles).as_deref(), Some("#94a3b8"));
        assert_eq!(name_color_hex(&[9], &roles), None);
    }

    #[test]
    fn everyone_offline_is_a_single_group() {
        let g = group_members(vec![m(1, "Zeca", Role::Owner, false), m(2, "Ana", Role::Member, false)], &[]);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].title, "OFFLINE");
    }

    #[test]
    fn empty_groups_are_omitted() {
        let g = group_members(vec![m(1, "Zeca", Role::Owner, true)], &[]);
        assert_eq!(g.len(), 1);
        assert_eq!(g[0].title, "DONO");
    }

    #[test]
    fn log_text_is_friendly() {
        assert_eq!(describe_log("role_create", "Amigo", "a,b").0, "Criou o cargo Amigo");
        assert_eq!(describe_log("role_create", "Amigo", "a,b").1, "2 permissões");
        assert_eq!(describe_log("role_assign", "carlos", "Visor").0, "Deu o cargo Visor a carlos");
        assert_eq!(describe_log("algo_novo", "x", "").0, "algo_novo x");
    }
}

#[cfg(test)]
mod log_detail_tests {
    use super::*;

    #[test]
    fn table_shows_only_the_first_line() {
        let (frase, resumo) = describe_log("role_update", "Admin", "Desativou: Ver os logs\n\nANTES\nNome: Admin");
        assert_eq!(frase, "Editou o cargo Admin");
        assert_eq!(resumo, "Desativou: Ver os logs");
        assert_eq!(describe_log("role_assign", "ana", "Visor\n\nANTES\nx").0, "Deu o cargo Visor a ana");
        assert_eq!(describe_log("message_edit", "geral", "Antes: oi\nDepois: olá").1, "Antes: oi");
    }

    #[test]
    fn old_permission_lists_become_readable_in_the_modal() {
        let full = full_detail("role_update", "view_logs,mute_members");
        assert!(full.contains("Ver os logs") && full.contains("Mutar microfone"), "{full}");
        // entradas antigas de cargo base só guardavam a chave
        assert!(full_detail("role_update", "admin").contains("antes do detalhamento"));
        assert_eq!(full_detail("channel_update", "Nome: a → b"), "Nome: a → b");
        assert!(full_detail("channel_update", "").contains("Sem detalhes"));
    }
}
