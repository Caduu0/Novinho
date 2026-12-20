//! Texto das linhas do log (cópia do app de PC: client-core/src/view.rs, describe_log).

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

