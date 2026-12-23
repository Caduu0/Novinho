//! Painel de administração: carregar as abas, salvar cargos, convites e contas, e o que é só dele.

use super::*;

fn backup_busy(c: &Ctx, text: &'static str) {
    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Admin>().set_backup_busy(text.into()));
}

pub(super) fn dmhm(ms: i64) -> String {
    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%d/%m %H:%M").to_string())
        .unwrap_or_default()
}

/// Data e hora completas (janela "Ver mais" dos logs).
pub(super) fn parse_universal(uses: &str, days: &str, never: bool) -> Result<(i32, Option<i32>), &'static str> {
    let uses = uses.trim().parse::<i32>().ok().filter(|u| (1..=100).contains(u)).ok_or("Usos: digite um número de 1 a 100.")?;
    if never {
        return Ok((uses, None));
    }
    let days = days.trim().parse::<i32>().ok().filter(|d| (1..=365).contains(d)).ok_or("Validade: digite de 1 a 365 dias.")?;
    Ok((uses, Some(days)))
}

#[cfg(test)]
mod invite_tests {
    use super::parse_universal;

    #[test]
    fn junk_never_becomes_an_invite_that_never_expires() {
        assert_eq!(parse_universal("1", "", true), Ok((1, None)));
        assert_eq!(parse_universal(" 5 ", "7", false), Ok((5, Some(7))));
        for bad in ["", "abc", "0", "366", "-1"] {
            assert!(parse_universal("1", bad, false).is_err(), "dias {bad:?}");
        }
        for bad in ["", "abc", "0", "500"] {
            assert!(parse_universal(bad, "", true).is_err(), "usos {bad:?}");
        }
    }
}

pub(super) fn full_date(ms: i64) -> String {

    use chrono::TimeZone;
    chrono::Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|t| t.format("%d/%m/%Y às %H:%M:%S").to_string())
        .unwrap_or_default()
}

/// "em 3 dias", "em 5 h", "agora" a partir de ms restantes.

/// Data e hora deste PC no formato pedido.
pub(super) fn format_date(ms: i64, fmt: &str) -> String {
    use chrono::TimeZone;
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format(fmt).to_string()).unwrap_or_default()
}

pub(super) fn expires_in(ms: i64) -> String {
    let h = ms / 3_600_000;
    if h >= 48 {
        format!("em {} dias", h / 24)
    } else if h >= 1 {
        format!("em {h} h")
    } else {
        "em < 1 h".into()
    }
}

/// Limites da posição ao arrastar um cargo: do primeiro cargo que dá para mexer até antes do Membro.
pub(super) fn role_slots(roles: &[RoleDef]) -> (i32, i32) {
    let my_rank = MY_RANK.load(std::sync::atomic::Ordering::Relaxed);
    // do meu cargo para cima nada se move (o Dono supremo, rank -1, move todos)
    let min = roles.iter().filter(|r| r.position <= my_rank).count() as i32;
    (min, (roles.len() as i32 - 1).max(min))
}

pub(super) fn role_rows(roles: &[RoleDef], q: &str) -> Vec<RoleRow> {
    let my_rank = MY_RANK.load(std::sync::atomic::Ordering::Relaxed);
    roles
        .iter()
        .filter(|r| q.is_empty() || r.name.to_lowercase().contains(q))
        .map(|r| RoleRow {
            base: r.base.clone().into(),
            id: r.id.to_string().into(),
            name: r.name.clone().into(),
            color: parse_hex(&r.color).unwrap_or_else(|| rgb(0x5865f2)),
            members: r.members.to_string().into(),
            perms: format!("{} permissões", r.perms.len()).into(),
            // só se mexe em cargos abaixo do seu mais alto (Dono e Membro são cargos comuns)
            can_edit: my_rank < r.position,
            can_drag: my_rank < r.position,
            is_default: r.is_default,
            separate: r.separate,
            mentionable: r.mentionable,
        })
        .collect()
}

/// Conta aberta na janela de perfil e os valores originais dos campos (para saber o que mudou ao salvar).
static CARD_USER: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
/// Id da conta `user`, se for a da janela de perfil.
pub(super) fn card_id_of(user: &str) -> Option<Id> {
    let id = CARD_ID.load(std::sync::atomic::Ordering::Relaxed);
    (id != 0 && CARD_USER.lock().unwrap().as_str() == user).then_some(id)
}

/// Id da última conta mostrada na janela de perfil (para atualizar a foto e o banner dela).
static CARD_ID: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
static CARD_ORIG: std::sync::Mutex<(String, String, String, String)> = std::sync::Mutex::new((String::new(), String::new(), String::new(), String::new()));

/// Em que aba do editor de cargo a permissão aparece: 1 gerais, 2 administrativas, 3 VIP.
fn perm_group(p: Perm) -> i32 {
    match p {
        Perm::DirectMessages | Perm::CreateInvites | Perm::RequireTwoFactor | Perm::RemoteAccess => 1,
        Perm::AnimatedBanner | Perm::CustomBackground | Perm::IgnoreLimits => 3,
        Perm::VipThemes | Perm::VipColors | Perm::VipCorners | Perm::VipFont | Perm::VipFrame | Perm::VipSounds | Perm::VipLayout => 3,
        _ => 2,
    }
}

#[cfg(test)]
mod role_tab_tests {
    use super::*;

    #[test]
    fn cada_permissao_fica_na_aba_certa() {
        let of = |g| Perm::ALL.into_iter().filter(|p| perm_group(*p) == g).collect::<Vec<_>>();
        assert_eq!(of(1), vec![Perm::CreateInvites, Perm::RequireTwoFactor, Perm::DirectMessages, Perm::RemoteAccess]);
        assert_eq!(of(3), vec![Perm::AnimatedBanner, Perm::CustomBackground, Perm::IgnoreLimits, Perm::VipThemes, Perm::VipColors, Perm::VipCorners, Perm::VipFont, Perm::VipFrame, Perm::VipSounds, Perm::VipLayout]);
        // painel e abas são sempre administrativos
        assert!(Perm::ALL.into_iter().filter(|p| p.is_tab() || *p == Perm::AdminPanel).all(|p| perm_group(p) == 2));
    }

    #[test]
    fn a_aba_dm_nao_e_confundida_com_a_coroa() {
        // DM é a quinta aba (índice 4) de quem não tem a Coroa: tem que continuar aberta
        assert!(4 < card_tabs(false, true));
        assert!(5 < card_tabs(true, true));
        assert!(4 >= card_tabs(false, false));
    }
}

impl Ctx {
    /// Preenche a janela de perfil com os dados de `au` (chamar numa thread, com a API pronta).
    /// `fresh`: também refaz os campos de texto (ao abrir e depois de salvar).
    pub(super) fn fill_user_card(&self, api: &Api, au: AdminUser, fresh: bool) {
        let (me, perms) = {
            let s = self.st.lock().unwrap();
            (s.user.clone(), s.perms.clone())
        };
        let Some(me) = me else { return };
        let has = |k: &str| perms.contains(k);
        let u = au.user.clone();
        let is_self = u.id == me.id;
        let manageable = i_manage(&me, u.id, u.role);
        let can_edit = has("edit_users") && (is_self || manageable);
        let can_disable = has("disable_users") && !is_self && manageable;
        let can_delete = has("delete_users") && !is_self && manageable;
        // nos próprios cargos só o Dono supremo mexe (mesma regra do servidor)
        let can_roles = has("manage_roles") && manageable && (!is_self || me.id == supreme_id());
        // só o dono mexe em senha e 2FA dos outros, e só de quem está abaixo; nunca no Dono supremo
        // o Dono supremo também pode, na própria conta (desativar e excluir a si mesmo, não: sem volta)
        let can_reset = (me.role == Role::Owner && !is_self && u.id != supreme_id() && manageable) || (is_self && me.id == supreme_id());
        let can_base = me.role == Role::Owner && u.id != supreme_id();
        // opções da coroa: só o Dono supremo, no próprio perfil
        let can_crown = is_self && me.id == supreme_id();
        // aba DM: donos e quem tem "Gerenciar DMs", em quem está abaixo (ou em si)
        let can_dms = (me.role == Role::Owner || has("manage_dms")) && (is_self || manageable);
        // só oferece cargos cujas permissões quem edita também tem (ninguém dá o que não tem)
        let all_roles = api.list_roles().unwrap_or_default();
        // todos os cargos da pessoa, do mais alto ao mais baixo, para o cabecalho do perfil
        let roles_text = {
            let mut mine: Vec<&RoleDef> = all_roles.iter().filter(|r| has_role(&au.user, &au.roles, r)).collect();
            mine.sort_by_key(|r| (r.position, r.id));
            role_line(mine.iter().map(|r| r.name.clone()).collect(), !all_roles.is_empty(), u.role)
        };
        let opts: Vec<RoleOpt> = all_roles
            .into_iter()
            .filter(|r| me.role == Role::Owner || r.perms.iter().all(|p| perms.contains(p)))
            .map(|r| RoleOpt {
                id: r.id.to_string().into(),
                name: r.name.clone().into(),
                color: parse_hex(&r.color).unwrap_or_else(|| rgb(0x5865f2)),
                has: has_role(&au.user, &au.roles, &r),
            })
            .collect();
        let online = self.st.lock().unwrap().members.iter().any(|m| m.user.id == u.id && m.online);
        if !extras::image_of('b', u.id).is_some() {
            extras::fetch_into_cache(api, 'b', u.id);
        }
        let email = au.email.clone().unwrap_or_default();
        *CARD_ORIG.lock().unwrap() = (u.username.clone(), u.display_name.clone(), email.clone(), au.bio.clone());
        let act = api.user_activity(&u.username).ok();
        let now = chrono::Local::now().timestamp_millis();
        let when = |t: i64| format!("{} · {}", format_date(t, "%d/%m/%Y às %H:%M"), invites::ago(now - t));
        let joined = if au.created_at > 0 { when(au.created_at) } else { "—".into() };
        let seen = act.as_ref().and_then(|a| a.last_online);
        let last = match (&act, seen) {
            (Some(a), _) if a.online => "Online agora".to_string(),
            (_, Some(t)) => when(t),
            (Some(_), None) => "Nunca".to_string(),
            (None, None) => "—".to_string(),
        };
        // por onde entrou por último (o site avisa se é celular ou computador)
        let platform = match act.as_ref().map(|a| a.last_platform.as_str()).unwrap_or("") {
            "mobile" => "Celular",
            "pc" | "web" => "Navegador",
            "app" => "App de PC",
            _ => "Sem registro",
        };
        let seen_ago = seen.map(|t| invites::ago(now - t)).unwrap_or_default();
        // fotos de quem essa pessoa convidou
        let invited: Vec<(Option<Id>, String, String, String)> = {
            let s = self.st.lock().unwrap();
            act.iter()
                .flat_map(|a| &a.invited)
                .map(|i| {
                    let id = s.members.iter().find(|m| m.user.username.eq_ignore_ascii_case(&i.username)).map(|m| m.user.id);
                    (id, i.username.clone(), i.name.clone(), format!("entrou em {}", format_date(i.at, "%d/%m/%Y")))
                })
                .collect()
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let k = w.global::<UserCard>();
            if k.get_username().as_str() != u.username.as_str() {
                return;
            }
            CARD_ID.store(u.id, std::sync::atomic::Ordering::Relaxed);
            let (ph, has_ph) = extras::photo_of(u.id);
            k.set_name(u.display_name.clone().into());
            k.set_initials(initials(&u.display_name).into());
            k.set_tint(tint_of(u.id));
            k.set_name_color(role_color_for(u.id, u.role));
            k.set_photo(ph);
            k.set_has_photo(has_ph);
            let banner = extras::image_of('b', u.id);
            k.set_has_banner(banner.is_some());
            k.set_banner(banner.unwrap_or_default());
            k.set_online(online);
            k.set_role_label(roles_text.into());
            k.set_role_key(u.role.as_str().into());
            k.set_joined(joined.into());
            k.set_last_seen(last.into());
            k.set_last_platform(platform.into());
            k.set_seen_ago(seen_ago.into());
            k.set_sessions(au.sessions.to_string().into());
            k.set_messages(invites::thousands(au.messages).into());
            let act = act.unwrap_or_default();
            k.set_files(if act.files > 0 { format!("{} ({})", invites::thousands(act.files), attach::size_text(act.file_bytes)) } else { "0".into() }.into());
            k.set_call_time(invites::call_time(act.call_seconds).into());
            k.set_can_invite(act.can_invite);
            k.set_invited_by(act.invited_by.unwrap_or_else(|| "Sem registro (conta antiga)".into()).into());
            k.set_invited(model(
                invited
                    .into_iter()
                    .map(|(id, username, name, when)| {
                        let (photo, has_photo) = id.map(extras::photo_of).unwrap_or_default();
                        InvitedRow { initials: initials(&name).into(), tint: tint_of(id.unwrap_or(0)), name: name.into(), username: username.into(), when: when.into(), photo, has_photo }
                    })
                    .collect::<Vec<_>>(),
            ));
            k.set_two_factor(au.two_factor);
            k.set_disabled(au.disabled);
            k.set_can_edit(can_edit);
            k.set_can_disable(can_disable);
            k.set_can_delete(can_delete);
            k.set_can_reset(can_reset);
            k.set_can_roles(can_roles);
            k.set_can_base_role(can_base);
            k.set_can_crown(can_crown);
            k.set_can_dms(can_dms);
            // só o dono libera o acesso remoto
            k.set_can_remote(me.role == Role::Owner);
            k.set_remote_allowed(act.remote_allowed);
            k.set_remote_locked(act.remote_locked);
            // só volta ao Perfil se a aba aberta deixou de existir
            if k.get_tab() >= card_tabs(can_crown, can_dms) {
                k.set_tab(0);
            }
            k.set_roles(model(opts));
            if fresh {
                k.set_f_username(u.username.clone().into());
                k.set_f_nick(u.display_name.clone().into());
                k.set_f_email(email.into());
                k.set_f_bio(au.bio.clone().into());
                k.set_busy(false);
            }
        });
    }

    pub(super) fn admin_msg(&self, ok: bool, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let a = w.global::<Admin>();
            push_toast(&w, ok, msg.clone());
            a.set_msg_ok(ok);
            a.set_msg(if ok { "".into() } else { msg.into() });
        });
    }

    /// Roda `f` numa thread, marcando o painel como ocupado até acabar.
    pub(super) fn admin_task(&self, f: impl FnOnce(&Ctx, Api) + Send + 'static) {
        let Some(api) = self.api() else { return };
        let c = self.clone();
        let _ = self.ui.upgrade_in_event_loop(|w| {
            let a = w.global::<Admin>();
            a.set_busy(true);
            a.set_msg("".into());
        });
        thread::spawn(move || {
            f(&c, api);
            let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Admin>().set_busy(false));
        });
    }

    /// O cargo atual libera a aba `tab` do painel?
    pub(super) fn tab_allowed(&self, tab: i32) -> bool {
        let perms = &self.st.lock().unwrap().perms;
        perms.contains("admin_panel") && Perm::tab(tab.max(0) as usize).map(|p| perms.contains(p.as_str())).unwrap_or(false)
    }

    /// Itens do bloco "Precisa da sua atenção": só o que o cargo pode ver; falha num item não derruba os outros.
    /// Últimas ações de atividade (para o bloco "Atividade recente"): (id, nome, frase, quando).
    fn recent_activity(&self, api: &Api, now: i64) -> Vec<(Option<Id>, String, String, String)> {
        if !self.tab_allowed(4) {
            return Vec::new();
        }
        let Ok(page) = api.logs(None, None, None, Some("activity")) else { return Vec::new() };
        let s = self.st.lock().unwrap();
        page.iter()
            .take(4)
            .map(|l| {
                let (phrase, _) = describe_log(&l.action, &l.target, &l.detail);
                let mut c = phrase.chars();
                let phrase = c.next().map(|f| f.to_lowercase().collect::<String>() + c.as_str()).unwrap_or_default();
                let id = s.members.iter().find(|m| m.user.display_name == l.actor_name || m.user.username == l.actor_name).map(|m| m.user.id);
                let when = ago(now, l.ts).replace("agora há pouco", "agora").replace("há ", "");
                (id, l.actor_name.clone(), phrase, when)
            })
            .collect()
    }

    fn attention_items(&self, api: &Api) -> Vec<AttnItem> {
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
        let day = 24 * 3600 * 1000;
        let mut out = Vec::new();
        // convites que vencem nas próximas 24 horas
        if self.tab_allowed(2) {
            if let Ok(list) = api.admin_invites(false) {
                let soon: Vec<_> = list.iter().filter(|i| i.expires_at.is_some_and(|t| t > now && t - now <= day)).collect();
                if !soon.is_empty() {
                    let (bold, rest) = if soon.len() == 1 {
                        (format!("Convite {}", soon[0].code), "vence nas próximas 24 horas".to_string())
                    } else {
                        (format!("{} convites", soon.len()), "vencem nas próximas 24 horas".to_string())
                    };
                    out.push(AttnItem { icon: 4, tint: slint::Color::from_rgb_u8(0xf5, 0xb3, 0x24), bold: bold.into(), rest: rest.into(), action: "Ver convites".into(), go: -2 });
                }
            }
        }
        // pedidos abertos em Melhorias (ainda sem lote)
        if self.tab_allowed(6) {
            if let Ok(l) = api.improvements() {
                let open: Vec<_> = l.items.iter().filter(|i| i.batch.is_none()).collect();
                if !open.is_empty() {
                    let bugs = open.iter().filter(|i| i.kind.starts_with("bug")).count();
                    let bold = if open.len() == 1 { "1 pedido aberto".to_string() } else { format!("{} pedidos abertos", open.len()) };
                    let rest = match bugs {
                        0 => "em Melhorias".to_string(),
                        1 => "em Melhorias, 1 é bug".to_string(),
                        n => format!("em Melhorias, {n} são bugs"),
                    };
                    out.push(AttnItem { icon: 45, tint: slint::Color::from_rgb_u8(0x8b, 0x5c, 0xf6), bold: bold.into(), rest: rest.into(), action: "Abrir".into(), go: 6 });
                }
            }
        }
        // senhas erradas nas últimas 24 horas
        if self.tab_allowed(4) {
            if let Ok(l) = api.logs(Some("login_fail"), None, None, None) {
                let recent: Vec<_> = l.iter().filter(|e| now - e.ts <= day && e.detail == "senha incorreta").collect();
                if !recent.is_empty() {
                    let mut who: Vec<&str> = recent.iter().map(|e| e.target.as_str()).collect();
                    who.sort();
                    who.dedup();
                    let bold = if recent.len() == 1 { "1 senha errada".to_string() } else { format!("{} senhas erradas", recent.len()) };
                    let rest = if who.len() == 1 { format!("na conta de {} nas últimas 24 horas", who[0]) } else { format!("em {} contas nas últimas 24 horas", who.len()) };
                    out.push(AttnItem { icon: 15, tint: slint::Color::from_rgb_u8(0xef, 0x44, 0x44), bold: bold.into(), rest: rest.into(), action: "Ver logs".into(), go: 4 });
                }
            }
        }
        out
    }

    /// Carrega os dados de uma aba (chamar dentro de `admin_task`).
    pub(super) fn admin_load(&self, api: &Api, tab: i32) {
        let r: Result<(), String> = (|| {
            match tab {
                0 => {
                    let t0 = std::time::Instant::now();
                    let o = api.overview()?;
                    let ping = t0.elapsed().as_millis();
                    let n_inv = o.invites;
                    // quem está em call agora e em qual sala
                    let (n_voice, room) = {
                        let s = self.st.lock().unwrap();
                        let mut rooms: Vec<Id> = s.voice_states.iter().map(|v| v.channel_id).collect();
                        rooms.sort_unstable();
                        rooms.dedup();
                        let room = match rooms.len() {
                            0 => "Ninguém em call".to_string(),
                            1 => s.channels.iter().find(|c| c.id == rooms[0]).map(|c| c.name.clone()).unwrap_or_default(),
                            n => format!("em {n} salas"),
                        };
                        (s.voice_states.len(), room)
                    };
                    // o bloco de atenção faz 3 consultas: renova no máximo a cada 30 s (a visão geral atualiza a cada 3 s)
                    static ATTN_AT: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
                    let now_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                    let attn = if now_ms - ATTN_AT.load(std::sync::atomic::Ordering::Relaxed) >= 30_000 {
                        ATTN_AT.store(now_ms, std::sync::atomic::Ordering::Relaxed);
                        let recent = self.recent_activity(api, now_ms);
                        let health = if self.tab_allowed(9) { api.system_health().ok() } else { None };
                        Some((self.attention_items(api), recent, health))
                    } else {
                        None
                    };
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_n_users(o.users.to_string().into());
                        a.set_n_channels(o.channels.to_string().into());
                        a.set_n_messages(o.messages.to_string().into());
                        a.set_n_online(o.online.to_string().into());
                        a.set_n_invites(n_inv.to_string().into());
                        a.set_n_voice(n_voice.to_string().into());
                        a.set_voice_room(room.into());
                        a.set_ping(format!("{ping} ms").into());
                        if let Some((attn, recent, health)) = attn {
                            a.set_attention(model(attn));
                            let recent: Vec<RecentItem> = recent
                                .into_iter()
                                .map(|(id, name, rest, when)| {
                                    let (photo, has_photo) = id.map(extras::photo_of).unwrap_or_default();
                                    RecentItem {
                                        initials: initials(&name).into(),
                                        tint: tint_of(id.unwrap_or(0)),
                                        photo,
                                        has_photo,
                                        bold: name.into(),
                                        rest: rest.into(),
                                        when: when.into(),
                                    }
                                })
                                .collect();
                            a.set_recent(model(recent));
                            a.set_ov_health(health.is_some());
                            if let Some(h) = health {
                                a.set_health_db(human_bytes(h.db_bytes).into());
                                a.set_health_tables_count(h.db_tables.to_string().into());
                                a.set_health_uptime(uptime_text(h.uptime_s).into());
                                a.set_health_version(h.version.clone().into());
                                a.set_health_backup_short(h.backup_short().into());
                                a.set_health_backup(h.backup.into());
                                a.set_health_backup_ok(h.backup_ok);
                            }
                        }
                    });
                }
                9 => {
                    let h = api.system_health()?;
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as i64).unwrap_or(0);
                    let routines: Vec<HealthRow> = h
                        .routines
                        .iter()
                        .map(|r| HealthRow {
                            name: r.name.clone().into(),
                            desc: r.desc.clone().into(),
                            every: r.every.clone().into(),
                            when: if r.last_ms == 0 {
                                if r.ok { "Ainda não rodou (o servidor acabou de ligar).".to_string() } else { "Nunca rodou.".to_string() }
                            } else {
                                format!("Última vez que deu certo: {}. {}", ago(now, r.last_ms), r.detail)
                            }
                            .into(),
                            ok: r.ok,
                        })
                        .collect();
                    let all_ok = h.routines.iter().all(|r| r.ok) && h.backup_ok;
                    let late = h.routines.iter().filter(|r| !r.ok).count();
                    let text = if late > 0 {
                        format!("{late} rotina(s) parada(s). Veja abaixo.")
                    } else if !h.backup_ok {
                        "As rotinas estão rodando, mas falta um backup recente fora da hospedagem.".to_string()
                    } else {
                        "As rotinas automáticas estão rodando e o backup está atualizado.".to_string()
                    };
                    let tables: Vec<HealthTable> = h
                        .tables
                        .iter()
                        .map(|t| HealthTable { name: t.name.clone().into(), // o banco só estima as linhas depois da manutenção automática; antes disso mostra "—" em vez de "0"
                        rows: if t.rows > 0 { format!("{} linhas", t.rows) } else { "—".to_string() }.into(), size: human_bytes(t.bytes).into() })
                        .collect();
                    let me = self.st.lock().unwrap().user.as_ref().map(|u| u.id);
                    let supreme = me == Some(supreme_id());
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_health_supreme(supreme);
                        a.set_health_ok(all_ok);
                        a.set_health_text(text.into());
                        a.set_health_routines(model(routines));
                        a.set_health_tables(model(tables));
                        a.set_health_db(human_bytes(h.db_bytes).into());
                        a.set_health_tables_count(h.db_tables.to_string().into());
                        a.set_health_uptime(uptime_text(h.uptime_s).into());
                        a.set_health_backup(h.backup.into());
                        a.set_health_backup_ok(h.backup_ok);
                        a.set_health_notify(h.notify_me);
                        a.set_health_smtp(h.smtp);
                    });
                }
                1 => {
                    let users = api.list_users()?;
                    // janela de perfil aberta: atualiza com os dados novos (cargos, desativado...)
                    let open_user = CARD_USER.lock().unwrap().clone();
                    if !open_user.is_empty() {
                        match users.iter().find(|a| a.user.username == open_user) {
                            Some(au) => self.fill_user_card(api, au.clone(), false),
                            None => {
                                // a conta foi excluída: fecha a janela
                                let gone = open_user.clone();
                                let _ = self.ui.upgrade_in_event_loop(move |w| {
                                    let k = w.global::<UserCard>();
                                    if k.get_username().as_str() == gone.as_str() {
                                        k.set_username("".into());
                                    }
                                });
                            }
                        }
                    }
                    let (my_id, my_user) = {
                        let s = self.st.lock().unwrap();
                        (
                            s.user.as_ref().map(|u| u.id),
                            s.user.clone(),
                        )
                    };
                    let my_perms = self.st.lock().unwrap().perms.clone();
                    let online_ids: std::collections::HashSet<Id> = self.st.lock().unwrap().members.iter().filter(|m| m.online).map(|m| m.user.id).collect();
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                    let has = |k: &str| my_perms.contains(k);
                    let rows: Vec<AdminMember> = users
                        .into_iter()
                        .map(|au| {
                            let email = au.email.unwrap_or_default();
                            let disabled = au.disabled;
                            let u = au.user;
                            let other = Some(u.id) != my_id && u.role != Role::Owner;
                            // hierarquia: só mexo em quem está abaixo do meu cargo mais alto (o Dono mexe em todos,
                            // menos no Dono supremo, que só ele mesmo mexe)
                            let below = my_user.as_ref().map(|m| i_manage(m, u.id, u.role)).unwrap_or(false);
                            let manageable = below;
                            AdminMember {
                                username: u.username.clone().into(),
                                initials: initials(&u.display_name).into(),
                                tint: tint_of(u.id),
                                name_color: role_color_for(u.id, u.role),
                                photo: extras::photo_of(u.id).0,
                                has_photo: extras::photo_of(u.id).1,
                                name: u.display_name.into(),
                                can_remove: other && has("delete_users") && manageable,
                                email: email.into(),
                                can_edit: has("edit_users") && (Some(u.id) == my_id || manageable),
                                can_disable: other && has("disable_users") && manageable,
                                disabled,
                                online: online_ids.contains(&u.id),
                                roles: model(
                                    roles_shown(u.id, u.role)
                                        .into_iter()
                                        .map(|r| RoleChip { name: r.name.into(), color: parse_hex(&r.color).unwrap_or(rgb(0x94a3b8)) })
                                        .collect(),
                                ),
                            }
                        })
                        .collect();
                    MEMBER_ROWS.with(|m| *m.borrow_mut() = rows.clone());
                    let q = w.global::<Admin>().get_member_search().to_string();
                    w.global::<Admin>().set_members(model(filter_members(&rows, &q)));
                    });
                }
                2 => {
                    let smtp = api.auth_config().map(|c| c.smtp).unwrap_or(false);
                    invites::store(api.admin_invites(false)?, api.admin_invites(true)?);
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        w.global::<Admin>().set_smtp(smtp);
                        invites::show(&w);
                    });
                }
                3 => {
                    let roles = api.list_roles()?;
                    self.st.lock().unwrap().roles = roles.clone();
                    let _ = self.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        let q = a.get_role_search().to_lowercase();
                        let (lo, hi) = role_slots(&roles);
                        a.set_slot_min(lo);
                        a.set_slot_max(hi);
                        let def = roles.iter().find(|r| r.is_default);
                        a.set_default_name(def.map(|r| r.name.clone()).unwrap_or_else(|| "Nenhum".into()).into());
                        a.set_default_color(def.and_then(|r| parse_hex(&r.color)).unwrap_or_else(|| rgb(0x94a3b8)));
                        a.set_roles(model(role_rows(&roles, &q)));
                        // cargo aberto no editor e sem alterações minhas: mostra o que o servidor tem agora
                        // (depois de salvar, ou quando outra pessoa mexe no cargo)
                        let open = a.get_role_edit().to_string();
                        if !open.is_empty() && open != "new" && !a.get_role_dirty() {
                            match roles.iter().find(|r| r.id.to_string() == open) {
                                Some(r) => {
                                    if *ROLE_SIG.lock().unwrap() != role_sig(r) {
                                        let tab = a.get_role_tab();
                                        a.invoke_open_role_editor(open.into());
                                        a.set_role_tab(tab);
                                    }
                                }
                                // o cargo foi apagado: o editor fecha
                                None => a.set_role_edit("".into()),
                            }
                        }
                    });
                }
                5 => {
                    let (cats, chans) = {
                        let s = self.st.lock().unwrap();
                        (s.categories.clone(), s.channels.clone())
                    };
                    let known: HashSet<Id> = cats.iter().map(|c| c.id).collect();
                    let mut rows: Vec<ChanRow> = Vec::new();
                    let mk = |c: &Channel| ChanRow {
                        id: c.id.to_string().into(),
                        name: c.name.clone().into(),
                        voice: c.kind == ChannelKind::Voice,
                        category: false,
                        cat_name: SharedString::new(),
                    };
                    for c in chans.iter().filter(|c| c.category_id.filter(|i| known.contains(i)).is_none()) {
                        rows.push(mk(c));
                    }
                    for cat in &cats {
                        rows.push(ChanRow {
                            id: cat.id.to_string().into(),
                            name: cat.name.to_uppercase().into(),
                            voice: false,
                            category: true,
                            cat_name: cat.name.clone().into(),
                        });
                        for c in chans.iter().filter(|c| c.category_id == Some(cat.id)) {
                            rows.push(mk(c));
                        }
                    }
                    let _ = self.ui.upgrade_in_event_loop(move |w| w.global::<Admin>().set_chans(model(rows)));
                }
6 => crate::improve::load_blocking(self, api),
                7 | 8 => return self.load_media(api, tab == 8),
                _ => return self.admin_load_logs(api, "", "", false),
            }
            Ok(())
        })();
        if let Err(e) = r {
            self.admin_msg(false, e);
        }
    }

    pub(super) fn admin_load_logs(&self, api: &Api, action: &str, actor: &str, more: bool) -> Result<(), String> {
        let before = if more { self.st.lock().unwrap().admin_logs.last().map(|l| l.id) } else { None };
        let category = LOG_CATEGORY.load(Ordering::SeqCst);
        // a ação é procurada pelo nome que aparece na tela (vira a lista de códigos)
        let action_q = novinho_client_core::view::log_action_query(action);
        let page = api.logs(
            Some(action_q.as_str()).filter(|s| !s.trim().is_empty()),
            Some(actor).filter(|s| !s.trim().is_empty()),
            before,
            match category {
                1 => Some("admin"),
                2 => Some("activity"),
                _ => None,
            },
        )?;
        // trocou de subaba enquanto esta resposta vinha: ela já não vale
        if LOG_CATEGORY.load(Ordering::SeqCst) != category {
            return Ok(());
        }
        let has_more = page.len() >= 50;
        let rows: Vec<LogRow> = {
            let mut s = self.st.lock().unwrap();
            if more {
                s.admin_logs.extend(page);
            } else {
                s.admin_logs = page;
            }
            s.admin_logs
                .iter()
                .map(|l| {
                    // só o visual: a ação crua (filtro e banco) continua igual
                    let (phrase, detail) = describe_log(&l.action, &l.target, &l.detail);
                    LogRow {
                        date: full_date(l.ts).into(),
                        full: full_detail(&l.action, &l.detail).into(),
                        time: dmhm(l.ts).into(),

                        actor: l.actor_name.clone().into(),
                        action: phrase.into(),
                        target: log_target_user(&l.action, &l.target).unwrap_or_default().into(),
                        detail: detail.into(),
                    }
                })
                .collect()
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let a = w.global::<Admin>();
            a.set_logs(model(rows));
            a.set_more_logs(has_more);
        });
        Ok(())
    }
}

/// Como o cargo aberto no editor estava quando o formulário foi preenchido.
static ROLE_SIG: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());

fn role_sig(r: &RoleDef) -> String {
    format!("{}|{}|{}|{}|{:?}", r.name, r.color, r.separate, r.mentionable, r.perms)
}

pub(super) const ADMIN_TAB_NAMES: [&str; 10] =
    ["Visão geral", "Membros", "Convites", "Cargos", "Logs", "Servidor", "Melhorias", "Galeria", "Lixeira", "Saúde"];

/// Linhas da aba Membros como vieram do servidor (a busca filtra sem pedir de novo).
// Fica na thread da tela: AdminMember tem imagem e lista do Slint, que não passam entre threads.
thread_local! {
    static MEMBER_ROWS: std::cell::RefCell<Vec<AdminMember>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// Filtra por nome, @ ou e-mail (sem diferença de maiúsculas).
fn filter_members(rows: &[AdminMember], q: &str) -> Vec<AdminMember> {
    let q = q.trim().trim_start_matches('@').to_lowercase();
    if q.is_empty() {
        return rows.to_vec();
    }
    rows.iter()
        .filter(|m| m.name.to_lowercase().contains(&q) || m.username.to_lowercase().contains(&q) || m.email.to_lowercase().contains(&q))
        .cloned()
        .collect()
}

/// "1,7 GB", "76,4 MB"...
pub(super) fn human_bytes(b: i64) -> String {
    let b = b.max(0) as f64;
    let (v, unit) = if b >= 1e9 { (b / 1e9, "GB") } else if b >= 1e6 { (b / 1e6, "MB") } else if b >= 1e3 { (b / 1e3, "KB") } else { (b, "B") };
    if unit == "B" { format!("{v:.0} B") } else { format!("{v:.1} {unit}").replace('.', ",") }
}

/// "agora há pouco", "há 5 min", "há 3 h"...
pub(super) fn ago(now: i64, then: i64) -> String {
    let s = ((now - then) / 1000).max(0);
    match s {
        0..=59 => "agora há pouco".into(),
        60..=3599 => format!("há {} min", s / 60),
        3600..=86399 => format!("há {} h", s / 3600),
        86400..=172_799 => "há 1 dia".into(),
        _ => format!("há {} dias", s / 86400),
    }
}

pub(super) fn uptime_text(s: i64) -> String {
    match s {
        0..=59 => format!("{s} s"),
        60..=3599 => format!("{} min", s / 60),
        3600..=86399 => format!("{} h", s / 3600),
        86400..=172_799 => "1 dia".into(),
        _ => format!("{} dias", s / 86400),
    }
}

/// Subaba dos Logs: 0 todos, 1 administrativos, 2 atividade.
pub(super) static LOG_CATEGORY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

/// Abas do painel na ordem da pessoa, só as que o cargo libera (a lista sai vazia sem o painel).
pub(super) fn build_tabs(order: &[i32], hidden: &[i32], perms: &std::collections::HashSet<String>) -> Vec<TabPref> {
    let n = ADMIN_TAB_NAMES.len() as i32;
    let allowed = |i: i32| perms.contains("admin_panel") && Perm::tab(i as usize).map(|p| perms.contains(p.as_str())).unwrap_or(false);
    let mut ids: Vec<i32> = Vec::new();
    for i in order.iter().copied().chain(0..n) {
        // Convites (2) virou a janela "Convidar pessoas" (botão na aba Membros)
        if (0..n).contains(&i) && i != 2 && !ids.contains(&i) && allowed(i) {
            ids.push(i);
        }
    }
    let all_hidden = ids.iter().all(|i| hidden.contains(i));
    ids.into_iter()
        .map(|id| TabPref { id, name: ADMIN_TAB_NAMES[id as usize].into(), shown: all_hidden || !hidden.contains(&id) })
        .collect()
}

/// Aplica a lista, guarda nas preferências e garante que a aba aberta continue visível.
pub(super) fn commit_tabs(c: &Ctx, w: &MainWindow, list: Vec<TabPref>) {
    let a = w.global::<Admin>();
    {
        let mut p = c.prefs.lock().unwrap();
        p.admin_tab_order = list.iter().map(|t| t.id).collect();
        p.admin_tab_hidden = list.iter().filter(|t| !t.shown).map(|t| t.id).collect();
        save_prefs(&p);
    }
    set_tabs(&a, list);
}

/// Mostra a lista de abas; se a aberta sumiu (ou o cargo mudou), vai para a primeira liberada.
pub(super) fn set_tabs(a: &Admin<'_>, list: Vec<TabPref>) {
    let cur = a.get_tab();
    let first = list.iter().find(|t| t.shown).map(|t| t.id).unwrap_or(-1);
    let cur_ok = list.iter().any(|t| t.id == cur && t.shown);
    a.set_tab_prefs(model(list));
    if !cur_ok {
        a.set_tab(first);
        if first >= 0 {
            a.invoke_load(first);
        }
    }
}

pub(super) fn wire_admin(window: &MainWindow, ctx: &Ctx) {
    wire_user_card(window, ctx);
    let a = window.global::<Admin>();
    {
        let w = window.as_weak();
        a.on_member_search_changed(move |q| {
            if let Some(w) = w.upgrade() {
                let rows = MEMBER_ROWS.with(|m| m.borrow().clone());
                w.global::<Admin>().set_members(model(filter_members(&rows, &q)));
            }
        });
    }
    // abas do painel: ordem e visibilidade escolhidas pela pessoa (guardadas nas preferências)
    {
        let (order, hidden) = {
            let p = ctx.prefs.lock().unwrap();
            (p.admin_tab_order.clone(), p.admin_tab_hidden.clone())
        };
        let list = build_tabs(&order, &hidden, &ctx.st.lock().unwrap().perms);
        a.set_tab(list.iter().find(|t| t.shown).map(|t| t.id).unwrap_or(-1));
        a.set_tab_prefs(model(list));
        let c = ctx.clone();
        let w = window.as_weak();
        a.on_tab_move(move |i, d| {
            let Some(w) = w.upgrade() else { return };
            let mut list: Vec<TabPref> = w.global::<Admin>().get_tab_prefs().iter().collect();
            let j = i + d;
            if i < 0 || j < 0 || i as usize >= list.len() || j as usize >= list.len() {
                return;
            }
            let t = list.remove(i as usize);
            list.insert(j as usize, t);
            commit_tabs(&c, &w, list);
        });
        let c = ctx.clone();
        let w = window.as_weak();
        a.on_tab_toggle(move |i| {
            let Some(w) = w.upgrade() else { return };
            let mut list: Vec<TabPref> = w.global::<Admin>().get_tab_prefs().iter().collect();
            if list.get_mut(i as usize).is_none() {
                return;
            }
            // sempre sobra pelo menos uma aba
            let others = list.iter().enumerate().filter(|(k, t)| *k != i as usize && t.shown).count();
            let t = &mut list[i as usize];
            if t.shown && others == 0 {
                return;
            }
            t.shown = !t.shown;
            commit_tabs(&c, &w, list);
        });
    }
    {
        let c = ctx.clone();
        a.on_refresh(move |tab, action, actor| {
            let Some(api) = c.api() else { return };
            let c = c.clone();
            if !c.tab_allowed(tab) {
                return;
            }
            let (action, actor) = (action.to_string(), actor.to_string());
            thread::spawn(move || {
                // erros de rede passam em silêncio: a próxima rodada tenta de novo
                if tab == 4 {
                    let _ = c.admin_load_logs(&api, &action, &actor, false);
                } else {
                    c.admin_load(&api, tab);
                }
            });
        });
        let c = ctx.clone();
        a.on_load(move |tab| c.admin_task(move |c, api| {
            c.refresh_perms();
            // aba que o cargo não libera: o refresh_perms já levou para a primeira liberada
            if c.tab_allowed(tab) {
                c.admin_load(&api, tab)
            }
        }));
    }
    {
        // Confirmações: 1 excluir usuário, 2 excluir canal, 3 excluir cargo, 4 desativar usuário,
        // 9 resetar senha, 10 resetar 2FA.
        let c = ctx.clone();
        a.on_confirm_run(move |kind, arg| {
            let arg = arg.to_string();
            c.admin_task(move |c, api| match kind {
                // bloquear alguém na minha DM
                12 => c.dm_block(&arg, true),
                // zerar a conversa de uma dupla (aba DM do membro): "membro outro"
                13 => {
                    let Some((member, other)) = arg.split_once(' ') else { return };
                    match api.member_dm_reset(member, other) {
                        Ok(()) => {
                            c.member_dms_load(member);
                            c.notify(true, "Conversa zerada.");
                        }
                        Err(e) => c.notify(false, e),
                    }
                }
                11 => {
                    backup_busy(c, "Enviando e restaurando…");
                    match api.import_backup(std::path::Path::new(&arg)) {
                        Ok(()) => c.notify(true, "Backup restaurado. O servidor reinicia em instantes; entre de novo se o app pedir."),
                        Err(e) => c.notify(false, e),
                    }
                    backup_busy(c, "");
                }
                1 => match api.delete_user(&arg) {
                    Ok(()) => {
                        c.admin_load(&api, 1);
                        c.reload_members();
                        c.notify(true, "Conta removida.");
                    }
                    Err(e) => c.notify(false, e),
                },
                2 => {
                    let Ok(cid) = arg.parse::<Id>() else { return };
                    match api.delete_channel(cid) {
                        Ok(()) => {
                            let guild = c.st.lock().unwrap().cur_guild;
                            c.on_event(Event::ChannelDelete { guild_id: guild, channel_id: cid });
                            c.notify(true, "Canal excluído.");
                        }
                        Err(e) => c.notify(false, e),
                    }
                }
                3 => {
                    let Ok(rid) = arg.parse::<Id>() else { return };
                    match api.delete_role(rid) {
                        Ok(()) => {
                            c.load_base_roles(&api);
                            c.reload_members();
                            c.admin_load(&api, 3);
                            c.notify(true, "Cargo excluído.");
                        }
                        Err(e) => c.notify(false, e),
                    }
                }
                9 => match api.admin_reset_password(&arg) {
                    Ok(()) => c.notify(true, "Senha temporária enviada para o e-mail da pessoa."),
                    Err(e) => c.notify(false, e),
                },
                10 => match api.admin_reset_2fa(&arg) {
                    Ok(()) => {
                        c.admin_load(&api, 1);
                        c.notify(true, "Verificação em duas etapas redefinida.");
                    }
                    Err(e) => c.notify(false, e),
                },
                6 => crate::improve::close_batch(c, &api),
                8 => {
                    if let Ok(id) = arg.parse::<Id>() {
                        crate::gallery::purge(c, id);
                    }
                }
                7 => {
                    if let Ok(id) = arg.parse::<Id>() {
                        crate::improve::delete(c, &api, id);
                    }
                }
                5 => {
                    let Ok(cid) = arg.parse::<Id>() else { return };
                    match api.delete_category(cid) {
                        Ok(()) => {
                            let guild = c.st.lock().unwrap().cur_guild;
                            c.reload_layout(guild);
                            c.notify(true, "Categoria excluída.");
                        }
                        Err(e) => c.notify(false, e),
                    }
                }
                4 => match api.set_disabled(&arg, true) {
                    Ok(_) => {
                        c.admin_load(&api, 1);
                        c.notify(true, "Usuário desativado.");
                    }
                    Err(e) => c.notify(false, e),
                },
                _ => {}
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_set_disabled(move |username, disabled| {
            let username = username.to_string();
            c.admin_task(move |c, api| match api.set_disabled(&username, disabled) {
                Ok(_) => {
                    c.admin_load(&api, 1);
                    c.notify(true, if disabled { "Usuário desativado." } else { "Usuário reativado." });
                }
                Err(e) => c.notify(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_toggle_role(move |username, role_id, add| {
            let (username, Ok(rid)) = (username.to_string(), role_id.parse::<Id>()) else { return };
            c.admin_task(move |c, api| match api.assign_role(&username, rid, add) {
                Ok(u) => {
                    let mine = c.st.lock().unwrap().user.as_ref().map(|m| m.id) == Some(u.user.id);
                    if mine {
                        c.refresh_perms();
                    }
                    c.admin_load(&api, 1);
                    c.notify(true, if add { "Cargo adicionado." } else { "Cargo removido." });
                }
                Err(e) => c.notify(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_default_search({
            let c = c.clone();
            move |q| {
                let rows = role_rows(&c.st.lock().unwrap().roles, &q.to_lowercase());
                if let Some(w) = c.ui.upgrade() {
                    w.global::<Admin>().set_default_roles(model(rows));
                }
            }
        });
        a.on_search_roles(move |q| {
            let q = q.to_lowercase();
            let rows = role_rows(&c.st.lock().unwrap().roles, &q);
            if let Some(w) = c.ui.upgrade() {
                w.global::<Admin>().set_roles(model(rows));
            }
        });
    }
    {
        let c = ctx.clone();
        a.on_set_default_role(move |id| {
            let Ok(rid) = id.parse::<Id>() else { return };
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.set_default_role(rid) {
                    Ok(_) => {
                        c.load_base_roles(&api);
                        c.reload_members();
                        c.admin_load(&api, 3);
                        c.notify(true, "Cargo padrão alterado.");
                    }
                    Err(e) => c.notify(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_open_role_editor(move |id| {
            let role = c.st.lock().unwrap().roles.iter().find(|r| r.id.to_string() == id.as_str()).cloned();
            let Some(w) = c.ui.upgrade() else { return };
            let rows: Vec<PermRow> = Perm::ALL
                .iter()
                .map(|p| PermRow {
                    key: p.as_str().into(),
                    label: p.label().into(),
                    // cargo novo: só a Visão geral já vem marcada
                    on: role.as_ref().map(|r| r.perms.iter().any(|x| x == p.as_str())).unwrap_or(*p == Perm::AdminTabOverview),
                    sub: p.is_tab(),
                    group: perm_group(*p),
                })
                .collect();
            let a = w.global::<Admin>();
            // o cargo Dono: só o Dono supremo (rank -1) mexe nas permissões dele
            a.set_role_locked(role.as_ref().map(|r| r.base == "owner").unwrap_or(false) && MY_RANK.load(std::sync::atomic::Ordering::Relaxed) >= 0);
            a.set_perm_rows(model(rows));
            a.set_role_separate(role.as_ref().map(|r| r.separate).unwrap_or(false));
            a.set_role_mentionable(role.as_ref().map(|r| r.mentionable).unwrap_or(false));
            a.set_role_name(role.as_ref().map(|r| r.name.clone()).unwrap_or_default().into());
            a.set_role_color(role.as_ref().map(|r| r.color.clone()).unwrap_or_else(|| "#f5b324".into()).into());
            a.set_role_tab(1);
            a.set_role_dirty(false);
            *ROLE_SIG.lock().unwrap() = role.as_ref().map(role_sig).unwrap_or_default();
            a.set_role_edit(id);
        });
    }
    {
        let c = ctx.clone();
        a.on_save_role(move |id, name, color| {
            let (id, name, color) = (id.to_string(), name.trim().to_string(), color.trim().to_string());
            if name.is_empty() {
                c.admin_msg(false, "Dê um nome ao cargo.");
                return;
            }
            let perms: Vec<String> = match c.ui.upgrade() {
                Some(w) => {
                    use slint::Model;
                    {
                        let rows: Vec<PermRow> = w.global::<Admin>().get_perm_rows().iter().collect();
                        let panel = rows.iter().any(|r| r.on && r.key == "admin_panel");
                        // abas só valem com o painel ligado
                        rows.iter().filter(|r| r.on && (!r.sub || panel)).map(|r| r.key.to_string()).collect()
                    }
                }
                None => return,
            };
            let (separate, mentionable) = match c.ui.upgrade() {
                Some(w) => (w.global::<Admin>().get_role_separate(), w.global::<Admin>().get_role_mentionable()),
                None => return,
            };
            c.admin_task(move |c, api| {
                let r = if id == "new" {
                    api.create_role(&name, &color, perms, separate, mentionable)
                } else {
                    match id.parse::<Id>() {
                        Ok(rid) => api.update_role(rid, &name, &color, perms, separate, mentionable),
                        Err(_) => return,
                    }
                };
                match r {
                    Ok(saved) => {
                        // continua aberto ao lado da lista, já mostrando o que foi salvo (cargo novo: abre o criado)
                        let shown = if id == "new" { saved.id.to_string() } else { id.clone() };
                        let _ = c.ui.upgrade_in_event_loop(move |w| {
                            let a = w.global::<Admin>();
                            a.set_role_dirty(false);
                            *ROLE_SIG.lock().unwrap() = String::new();
                            a.set_role_edit(shown.into());
                        });
                        c.load_base_roles(&api);
                        c.admin_load(&api, 3);
                        c.admin_load(&api, 1);
                        c.notify(true, "Cargo salvo.");
                    }
                    Err(e) => c.admin_msg(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_create_invite(move |uses, days| {
            // "Válido por" = 0 é "Nunca expira": só aí o campo de dias pode ficar vazio
            let never = c.ui.upgrade().is_some_and(|w| w.global::<Admin>().get_uni_preset() == 0);
            let (uses, days) = match parse_universal(&uses, &days, never) {
                Ok(v) => v,
                Err(e) => {
                    c.admin_msg(false, e);
                    return;
                }
            };

            c.admin_task(move |c, api| match api.create_account_invite_n(uses, days) {
                Ok(i) => {
                    let link = invite_link(&api.base, &i.code);
                    let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link.clone()));
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Admin>().set_new_link(link.into()));
                    c.admin_load(&api, 2);
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_download_backup(move || {
            let c = c.clone();
            thread::spawn(move || {
                let name = format!("novinho-backup-{}.zip", chrono::Local::now().format("%Y-%m-%d-%H%M"));
                let Some(path) = attach::save_dialog(&name) else { return };
                let Some(api) = c.api() else { return };
                backup_busy(&c, "Baixando o backup…");
                match api.download_backup(&path) {
                    Ok(()) => {
                        c.toast(true, format!("Backup salvo em {}", path.display()));
                        c.admin_load(&api, 9);
                    }
                    Err(e) => c.toast(false, e),
                }
                backup_busy(&c, "");
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_import_backup(move || {
            let c = c.clone();
            thread::spawn(move || {
                let Some(path) = extras::pick_backup() else { return };
                let name = path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default();
                let path = path.to_string_lossy().to_string();
                let _ = c.ui.upgrade_in_event_loop(move |w| {
                    let a = w.global::<Admin>();
                    a.set_confirm_title("Importar backup".into());
                    a.set_confirm_button("Substituir tudo".into());
                    a.set_confirm_text(format!("Voltar o servidor para o backup \"{name}\"? TUDO o que existe hoje (contas, mensagens, fotos, configurações) é substituído, e o que foi criado depois do backup se perde. Baixe um backup de agora antes, se quiser poder voltar.").into());
                    a.set_confirm_arg(path.into());
                    a.set_confirm(11);
                });
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_set_health_notify(move |on| {
            c.admin_task(move |c, api| {
                if let Err(e) = api.set_health_notify(on) {
                    c.admin_msg(false, e);
                    c.admin_load(&api, 9);
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_create_temp(move |uses, days, hours| {
            let (uses, days) = match parse_universal(&uses, &days, false) {
                Ok(v) => v,
                Err(e) => {
                    c.admin_msg(false, e);
                    return;
                }
            };
            let Some(hours) = hours.trim().parse::<i32>().ok().filter(|h| (1..=24).contains(h)) else {
                c.admin_msg(false, "Conta dura: digite de 1 a 24 horas.");
                return;
            };
            c.admin_task(move |c, api| match api.create_temp_invite(uses, days.unwrap_or(7), hours) {
                Ok(i) => {
                    let link = invite_link(&api.base, &i.code);
                    let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link.clone()));
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Admin>().set_new_link(link.into()));
                    c.admin_load(&api, 2);
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_create_single(move |email, days, send| {
            let email = email.trim().to_string();
            if email.is_empty() {
                c.admin_msg(false, "Informe o e-mail da pessoa.");
                return;
            }
            let Ok(days) = days.trim().parse::<i32>() else {
                c.admin_msg(false, "Validade: informe o número de dias.");
                return;
            };
            if !(1..=365).contains(&days) {
                c.admin_msg(false, "Validade: de 1 a 365 dias.");
                return;
            }
            c.admin_task(move |c, api| {
                // a tela pode ainda não saber que o servidor envia e-mail: pergunta de novo antes de só gerar o link
                let send = send || match api.auth_config() {
                    Ok(cfg) => cfg.smtp,
                    Err(e) => return c.admin_msg(false, e),
                };
                match api.create_single_invite(&email, days, send) {
                Ok(i) => {
                    let link = invite_link(&api.base, &i.code);
                    if !(send && i.emailed) {
                        let _ = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link.clone()));
                    }
                    // Enviado por e-mail: não há link para mostrar/copiar.
                    let l = if send && i.emailed { String::new() } else { link.clone() };
                    let _ = c.ui.upgrade_in_event_loop(move |w| {
                        let a = w.global::<Admin>();
                        a.set_new_link(l.into());
                        a.set_single_email("".into());
                    });
                    c.admin_load(&api, 2);
                    if send && i.emailed {
                        c.admin_msg(true, format!("Convite enviado para {email}."));
                    } else if send {
                        c.admin_msg(false, "Não consegui enviar o e-mail. O link foi copiado: mande você mesmo.");
                    } else {
                        c.admin_msg(false, "Este servidor não envia e-mail. O link foi copiado: mande você mesmo.");
                    }
                }
                Err(e) => c.admin_msg(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_update_user(move |orig, new_name, new_email| {
            let (orig, new_name, new_email) = (orig.to_string(), new_name.trim().to_string(), new_email.trim().to_string());
            c.admin_task(move |c, api| {
                let n = Some(new_name.as_str()).filter(|n| !n.is_empty() && *n != orig);
                let e = Some(new_email.as_str()).filter(|e| !e.is_empty());
                match api.admin_update_user(&orig, n, e) {
                    Ok(u) => {
                        let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Admin>().set_edit_user("".into()));
                        // Se editei a mim mesmo, o menu e Minha conta precisam refletir.
                        let mine = {
                            let mut s = c.st.lock().unwrap();
                            match s.user.as_mut() {
                                Some(me) if me.id == u.user.id => {
                                    me.username = u.user.username.clone();
                                    me.display_name = u.user.display_name.clone();
                                    true
                                }
                                _ => false,
                            }
                        };
                        if mine {
                            c.push_sidebar();
                            c.refresh_my_email();
                        }
                        c.admin_load(&api, 1);
                        c.admin_msg(true, "Conta atualizada.");
                    }
                    Err(e) => c.admin_msg(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_copy_link(move |code| {
            let Some(api) = c.api() else { return };
            let link = invite_link(&api.base, &code);
            let ok = arboard::Clipboard::new().and_then(|mut cb| cb.set_text(link)).is_ok();
            c.admin_msg(ok, if ok { "Link copiado." } else { "Não consegui copiar." });
        });
    }
    {
        let c = ctx.clone();
        a.on_remove_user(move |username| {
            let username = username.to_string();
            c.admin_task(move |c, api| match api.delete_user(&username) {
                Ok(()) => {
                    c.admin_load(&api, 1);
                    c.admin_msg(true, "Conta removida.");
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let weak = window.as_weak();
        a.on_filter_invites(move || {
            if let Some(w) = weak.upgrade() {
                invites::show(&w);
            }
        });
    }
    {
        let c = ctx.clone();
        a.on_revoke(move |code| {
            let code = code.to_string();
            c.admin_task(move |c, api| match api.revoke_invite(&code) {
                Ok(()) => {
                    c.admin_load(&api, 2);
                    c.admin_msg(true, "Convite revogado.");
                }
                Err(e) => c.admin_msg(false, e),
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_set_log_category(move |category| {
            LOG_CATEGORY.store(category, Ordering::SeqCst);
            let Some(w) = c.ui.upgrade() else { return };
            let a = w.global::<Admin>();
            // a lista da subaba anterior some na hora
            a.set_logs(model(Vec::new()));
            a.set_more_logs(false);
            a.invoke_search_logs(a.get_log_action(), a.get_log_actor());
        });
    }
    {
        let c = ctx.clone();
        a.on_search_logs(move |action, actor| {
            let (action, actor) = (action.to_string(), actor.to_string());
            c.admin_task(move |c, api| {
                if let Err(e) = c.admin_load_logs(&api, &action, &actor, false) {
                    c.admin_msg(false, e);
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_more_logs_clicked(move || {
            let (action, actor) = match c.ui.upgrade() {
                Some(w) => {
                    let a = w.global::<Admin>();
                    (a.get_log_action().to_string(), a.get_log_actor().to_string())
                }
                None => return,
            };
            c.admin_task(move |c, api| {
                if let Err(e) = c.admin_load_logs(&api, &action, &actor, true) {
                    c.admin_msg(false, e);
                }
            });
        });
    }
}

/// Soltar um item arrastado (pessoa na call, canal ou categoria) sobre outro.
pub(super) fn wire_role_members(window: &MainWindow, ctx: &Ctx) {
    let a = window.global::<Admin>();
    {
        let c = ctx.clone();
        a.on_open_role_members(move |id| {
            let Ok(rid) = id.parse::<Id>() else { return };
            let c = c.clone();
            thread::spawn(move || {
                let Some(api) = c.api() else { return };
                match api.list_users() {
                    Ok(users) => {
                        let name = c.st.lock().unwrap().roles.iter().find(|r| r.id == rid).map(|r| r.name.clone()).unwrap_or_default();
                        {
                            let mut s = c.st.lock().unwrap();
                            s.role_users = users;
                            s.role_add_q.clear();
                        }
                        c.push_role_members(rid, name, true);
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        });
    }
    {
        let c = ctx.clone();
        a.on_role_add_search_changed(move |q| {
            c.st.lock().unwrap().role_add_q = q.to_string();
            let Some(w) = c.ui.upgrade() else { return };
            let Ok(rid) = w.global::<Admin>().get_role_members_id().parse::<Id>() else { return };
            let rows = role_member_rows(&c.st.lock().unwrap().role_users, rid, q.as_str(), false);
            w.global::<Admin>().set_role_add_list(model(rows));
        });
    }
    for add in [false, true] {
        let c = ctx.clone();
        let handler = move |id: SharedString, username: SharedString| {
            let (Ok(rid), username) = (id.parse::<Id>(), username.to_string()) else { return };
            c.admin_task(move |c, api| {
                // Dono e Admin entram e saem como qualquer outro cargo (a pessoa pode ter vários)
                let res = api.assign_role(&username, rid, add).map(|_| ());
                match res {
                    Ok(()) => {
                        if let Ok(users) = api.list_users() {
                            c.st.lock().unwrap().role_users = users;
                        }
                        let name = c.st.lock().unwrap().roles.iter().find(|r| r.id == rid).map(|r| r.name.clone()).unwrap_or_default();
                        c.push_role_members(rid, name, false);
                        c.admin_load(&api, 3);
                        c.reload_members();
                        c.refresh_perms();
                        c.toast(true, if add { "Pessoa adicionada ao cargo." } else { "Pessoa removida do cargo." });
                    }
                    Err(e) => c.toast(false, e),
                }
            });
        };
        if add {
            a.on_role_member_add(handler);
        } else {
            a.on_role_member_remove(handler);
        }
    }
}

impl Ctx {
    /// Mostra a lista de pessoas do cargo `rid` a partir das contas já carregadas.
    pub(super) fn push_role_members(&self, rid: Id, name: String, open: bool) {
        let (users, q) = {
            let s = self.st.lock().unwrap();
            (s.role_users.clone(), s.role_add_q.clone())
        };
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let members = role_member_rows(&users, rid, "", true);
            let cands = role_member_rows(&users, rid, &q, false);
            let a = w.global::<Admin>();
            if open {
                a.set_role_members_name(name.into());
                a.set_role_add_open(false);
                a.set_role_members_id(rid.to_string().into());
            }
            a.set_role_members(model(members));
            a.set_role_add_list(model(cands));
        });
    }
}



/// Janela de perfil da conta (aba Membros): abrir, atualizar e salvar.
fn wire_user_card(window: &MainWindow, ctx: &Ctx) {
    let k = window.global::<UserCard>();
    {
        let c = ctx.clone();
        k.on_open_card(move |username| {
            let username = username.to_string();
            *CARD_USER.lock().unwrap() = username.clone();
            CARD_ID.store(0, std::sync::atomic::Ordering::Relaxed);
            if let Some(w) = c.ui.upgrade() {
                let k = w.global::<UserCard>();
                k.set_tab(0);
                k.set_window(0);
                k.set_can_edit(false);
                w.global::<Dm>().set_admin_rows(Default::default());
                w.global::<Dm>().set_admin_mode(-1);
                k.set_msg("".into());
                k.set_busy(false);
                k.set_has_banner(false);
                k.set_username(username.clone().into());
            }
            let Some(api) = c.api() else { return };
            let c = c.clone();
            thread::spawn(move || match api.list_users() {
                Ok(users) => match users.into_iter().find(|a| a.user.username == username) {
                    Some(au) => c.fill_user_card(&api, au, true),
                    None => c.card_error("Essa conta não existe mais."),
                },
                Err(e) => c.card_error(e),
            });
        });
    }
    {
        let c = ctx.clone();
        k.on_save(move || {
            let Some(w) = c.ui.upgrade() else { return };
            let k = w.global::<UserCard>();
            let (o_user, o_nick, o_mail, o_bio) = CARD_ORIG.lock().unwrap().clone();
            let (f_user, f_nick, f_mail, f_bio) = (
                k.get_f_username().trim().to_string(),
                k.get_f_nick().trim().to_string(),
                k.get_f_email().trim().to_string(),
                k.get_f_bio().trim().to_string(),
            );
            if f_user.is_empty() || f_nick.is_empty() || f_mail.is_empty() {
                k.set_msg_ok(false);
                k.set_msg("Nome único, apelido e e-mail não podem ficar vazios.".into());
                return;
            }
            if f_bio.chars().count() > 190 {
                k.set_msg_ok(false);
                k.set_msg("A descrição pode ter no máximo 190 letras.".into());
                return;
            }
            let req = novinho_proto::AdminUpdateUserReq {
                username: Some(f_user.clone()).filter(|v| *v != o_user),
                display_name: Some(f_nick).filter(|v| *v != o_nick),
                email: Some(f_mail).filter(|v| *v != o_mail),
                bio: Some(f_bio).filter(|v| *v != o_bio),
            };
            if req.username.is_none() && req.display_name.is_none() && req.email.is_none() && req.bio.is_none() {
                k.set_msg_ok(true);
                k.set_msg("Nada foi alterado.".into());
                return;
            }
            k.set_busy(true);
            k.set_msg("".into());
            let Some(api) = c.api() else { return };
            let c = c.clone();
            thread::spawn(move || match api.admin_update_profile(&o_user, req) {
                Ok(au) => {
                    let new_user = au.user.username.clone();
                    *CARD_USER.lock().unwrap() = new_user.clone();
                    let mine = {
                        let mut s = c.st.lock().unwrap();
                        match s.user.as_mut() {
                            Some(me) if me.id == au.user.id => {
                                me.username = au.user.username.clone();
                                me.display_name = au.user.display_name.clone();
                                true
                            }
                            _ => false,
                        }
                    };
                    if mine {
                        c.push_sidebar();
                        c.refresh_my_email();
                    }
                    let un = new_user.clone();
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<UserCard>().set_username(un.into()));
                    c.fill_user_card(&api, au, true);
                    let _ = c.ui.upgrade_in_event_loop(|w| {
                        let k = w.global::<UserCard>();
                        k.set_msg_ok(true);
                        k.set_msg("Perfil atualizado.".into());
                        push_toast(&w, true, "Perfil atualizado.".into());
                    });
                    c.admin_load(&api, 1);
                }
                Err(e) => c.card_error(e),
            });
        });
    }
}

impl Ctx {
    /// A foto ou o banner da pessoa mudou: atualiza a janela de perfil, se for a dela que está aberta.
    pub(super) fn refresh_card_images(&self, api: &Api, id: Id) {
        if CARD_ID.load(std::sync::atomic::Ordering::Relaxed) != id {
            return;
        }
        if extras::image_of('b', id).is_none() {
            extras::fetch_into_cache(api, 'b', id);
        }
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let k = w.global::<UserCard>();
            if k.get_username().is_empty() || CARD_ID.load(std::sync::atomic::Ordering::Relaxed) != id {
                return;
            }
            let (photo, has_photo) = extras::photo_of(id);
            k.set_photo(photo);
            k.set_has_photo(has_photo);
            let banner = extras::image_of('b', id);
            k.set_has_banner(banner.is_some());
            k.set_banner(banner.unwrap_or_default());
        });
        // a lista de Membros atrás da janela também mostra a foto
        self.admin_load(api, 1);
    }

    fn card_error(&self, msg: impl Into<String>) {
        let msg = msg.into();
        let _ = self.ui.upgrade_in_event_loop(move |w| {
            let k = w.global::<UserCard>();
            k.set_busy(false);
            k.set_msg_ok(false);
            k.set_msg(msg.into());
        });
    }
}
