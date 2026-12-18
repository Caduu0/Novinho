//! Mensagem direta. A conversa é um canal escondido: só os dois participantes leem, sempre.
//! Nem Dono, nem administrador, nem "Gerenciar mensagens" passam por aqui.
use std::collections::HashSet;

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{delete, get, post, put},
    Json, Router,
};
use novinho_proto::{DmAccess, DmAccessReq, DmAdminRow, DmDto, DmHome, DmOpenResp, Event, Id, Perm, Role, User};

use crate::api::{can_act_on, find_user, is_supreme, perms_of, roles_changed};
use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::Auth;

/// Condição SQL que tira as conversas diretas das listas de canais (`c` = channels).
pub const NOT_DM: &str = "NOT EXISTS (SELECT 1 FROM dm_threads d WHERE d.channel_id = c.id)";

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/dms", get(home))
        .route("/dms/people", get(people_list))
        .route("/dms/{username}", post(open))
        .route("/dms/{username}/block", put(block).delete(unblock))
        .route("/dms/{username}/pin", put(pin).delete(unpin))
        .route("/admin/users/{username}/dms", get(admin_list))
        .route("/admin/users/{username}/dm-access", get(access_get).put(access_set))
        .route("/admin/users/{username}/dms/{other}", delete(admin_reset))
        .route("/admin/users/{username}/dms/{other}/block", put(admin_block).delete(admin_unblock))
        .route("/admin/users/{username}/dms/{other}/pin", put(admin_pin).delete(admin_unpin))
}

/// As duas pessoas do canal, se ele for uma conversa direta.
pub async fn pair_of(st: &AppState, channel: Id) -> AppResult<Option<(Id, Id)>> {
    Ok(sqlx::query_as("SELECT user_a, user_b FROM dm_threads WHERE channel_id = $1").bind(channel).fetch_optional(&st.db).await?)
}

/// A conta pode usar mensagens diretas agora (ativa e com a permissão)?
async fn usable(st: &AppState, id: Id) -> AppResult<bool> {
    let r: Option<(String, bool)> = sqlx::query_as("SELECT role, disabled FROM users WHERE id = $1").bind(id).fetch_optional(&st.db).await?;
    let Some((role, false)) = r else { return Ok(false) };
    let user = User { id, username: String::new(), display_name: String::new(), role: Role::parse(&role), avatar: None };
    Ok(perms_of(st, &user).await?.contains(&Perm::DirectMessages))
}

/// Quem abre uma conversa: um dos dois, e os dois com a permissão. Falha sempre como "não existe".
pub async fn require_participant(st: &AppState, uid: Id, (a, b): (Id, Id)) -> AppResult<()> {
    if (uid == a || uid == b) && usable(st, a).await? && usable(st, b).await? {
        Ok(())
    } else {
        Err(AppError::NotFound)
    }
}

/// (eu bloqueei, fui bloqueado)
async fn blocks(st: &AppState, me: Id, other: Id) -> AppResult<(bool, bool)> {
    let rows: Vec<(Id,)> = sqlx::query_as("SELECT blocker FROM dm_blocks WHERE (blocker = $1 AND blocked = $2) OR (blocker = $2 AND blocked = $1)")
        .bind(me)
        .bind(other)
        .fetch_all(&st.db)
        .await?;
    Ok((rows.iter().any(|r| r.0 == me), rows.iter().any(|r| r.0 == other)))
}

/// Escrever, reagir ou editar: numa conversa direta, não pode com bloqueio de qualquer lado.
pub async fn require_unblocked(st: &AppState, channel: Id) -> AppResult<()> {
    let Some((a, b)) = pair_of(st, channel).await? else { return Ok(()) };
    if blocks(st, a, b).await? != (false, false) {
        return Err(AppError::Conflict("há um bloqueio nesta conversa"));
    }
    Ok(())
}

/// Avisa as duas pessoas para recarregarem a lista.
fn changed(st: &AppState, a: Id, b: Id) {
    for id in [a, b] {
        st.send_to(id, &Event::DmChanged);
    }
}

struct Person {
    user: User,
    disabled: bool,
    usable: bool,
}

async fn people(st: &AppState, except: Id) -> AppResult<Vec<Person>> {
    let rows: Vec<(Id, String, String, String, bool)> =
        sqlx::query_as("SELECT id, username, display_name, role, disabled FROM users WHERE id <> $1 ORDER BY lower(display_name), id")
            .bind(except)
            .fetch_all(&st.db)
            .await?;
    let mut out = Vec::new();
    for (id, username, display_name, role, disabled) in rows {
        let user = User { id, username, display_name, role: Role::parse(&role), avatar: None };
        let usable = perms_of(st, &user).await?.contains(&Perm::DirectMessages);
        out.push(Person { user, disabled, usable });
    }
    Ok(out)
}

/// Lista do botão "+": só contas ativas com chat liberado (e só para quem também tem chat liberado).
async fn people_list(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<novinho_proto::DmPerson>>> {
    if !perms_of(&st, &u).await?.contains(&Perm::DirectMessages) {
        return Ok(Json(vec![]));
    }
    let with_photo: std::collections::HashSet<Id> =
        sqlx::query_as::<_, (Id,)>("SELECT id FROM users WHERE avatar_img IS NOT NULL").fetch_all(&st.db).await?.into_iter().map(|r| r.0).collect();
    let list = people(&st, u.id)
        .await?
        .into_iter()
        .filter(|p| p.usable && !p.disabled)
        .map(|p| novinho_proto::DmPerson { has_avatar: with_photo.contains(&p.user.id), user: p.user })
        .collect();
    Ok(Json(list))
}

async fn pinned_of(st: &AppState, user: Id) -> AppResult<Id> {
    let r: Option<(Id,)> = sqlx::query_as("SELECT other_id FROM dm_pins WHERE user_id = $1").bind(user).fetch_optional(&st.db).await?;
    Ok(r.map(|r| r.0).unwrap_or(0))
}

async fn home(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<DmHome>> {
    if !perms_of(&st, &u).await?.contains(&Perm::DirectMessages) {
        return Ok(Json(DmHome::default()));
    }
    type Thread = (Id, Id, Id, Id, Option<i64>, Option<Id>, Option<i64>);
    let threads: Vec<Thread> = sqlx::query_as(
        "SELECT d.channel_id, d.user_a, d.user_b, d.opened_by, d.reset_at, \
                (SELECT max(id) FROM messages m WHERE m.channel_id = d.channel_id), \
                (SELECT max(created_at) FROM messages m WHERE m.channel_id = d.channel_id) \
         FROM dm_threads d WHERE d.user_a = $1 OR d.user_b = $1",
    )
    .bind(u.id)
    .fetch_all(&st.db)
    .await?;
    let pinned = pinned_of(&st, u.id).await?;
    let mine: Vec<(Id,)> = sqlx::query_as("SELECT blocked FROM dm_blocks WHERE blocker = $1").bind(u.id).fetch_all(&st.db).await?;
    let mut home = DmHome { blocked: mine.into_iter().map(|r| r.0).collect(), ..DmHome::default() };
    for p in people(&st, u.id).await? {
        let id = p.user.id;
        // sem a permissão some da lista (o histórico fica guardado)
        if !p.usable {
            continue;
        }
        if !p.disabled {
            home.people.push(id);
        }
        let thread = threads.iter().find(|t| t.1 == id || t.2 == id);
        let shown = pinned == id || thread.is_some_and(|t| t.3 == u.id || t.3 == 0 || t.4.is_some() || t.5.is_some());
        if !shown {
            continue;
        }
        let (blocked_by_me, blocked_me) = blocks(&st, u.id, id).await?;
        // conta desativada: o chat não abre, então nem o canal vai
        let open = thread.filter(|_| !p.disabled);
        home.items.push(DmDto {
            user: p.user,
            channel_id: open.map(|t| t.0),
            last_message_id: open.and_then(|t| t.5),
            last_at: open.and_then(|t| t.6.or(t.4)),
            pinned: pinned == id,
            blocked_by_me,
            blocked_me,
            disabled: p.disabled,
            reset: open.is_some_and(|t| t.4.is_some()),
        });
    }
    // fixado, depois a mais recente; desativadas no fim
    home.items.sort_by_key(|d| (d.disabled, !d.pinned, std::cmp::Reverse(d.last_at.unwrap_or(0))));
    Ok(Json(home))
}

/// O outro lado, quando eu tenho a permissão.
async fn target(st: &AppState, u: &User, username: &str) -> AppResult<User> {
    if !perms_of(st, u).await?.contains(&Perm::DirectMessages) {
        return Err(AppError::Forbidden);
    }
    let other = find_user(st, username).await?;
    if other.id == u.id {
        return Err(AppError::BadRequest("não dá para conversar consigo"));
    }
    Ok(other)
}

async fn open(State(st): State<AppState>, Auth(u): Auth, Path(username): Path<String>) -> AppResult<Json<DmOpenResp>> {
    let other = target(&st, &u, &username).await?;
    let (a, b) = (u.id.min(other.id), u.id.max(other.id));
    require_participant(&st, u.id, (a, b)).await?;
    let found: Option<(Id,)> =
        sqlx::query_as("SELECT channel_id FROM dm_threads WHERE user_a = $1 AND user_b = $2").bind(a).bind(b).fetch_optional(&st.db).await?;
    if let Some((channel_id,)) = found {
        // a outra pessoa tinha aberto e agora eu também: a conversa vazia aparece para os dois
        sqlx::query("UPDATE dm_threads SET opened_by = 0 WHERE channel_id = $1 AND opened_by <> $2").bind(channel_id).bind(u.id).execute(&st.db).await?;
        return Ok(Json(DmOpenResp { channel_id }));
    }
    let channel = st.ids.next();
    let mut tx = st.db.begin().await?;
    sqlx::query("INSERT INTO channels (id, guild_id, name, kind, created_at) SELECT $1, id, $2, 'text', $3 FROM guilds ORDER BY id LIMIT 1")
        .bind(channel)
        .bind(format!("dm-{channel}"))
        .bind(now_ms())
        .execute(&mut *tx)
        .await?;
    let new = sqlx::query("INSERT INTO dm_threads (channel_id, user_a, user_b, opened_by) VALUES ($1,$2,$3,$4) ON CONFLICT (user_a, user_b) DO NOTHING")
        .bind(channel)
        .bind(a)
        .bind(b)
        .bind(u.id)
        .execute(&mut *tx)
        .await?;
    if new.rows_affected() == 0 {
        // a outra pessoa abriu no mesmo instante: vale a dela
        tx.rollback().await?;
        let (channel_id,): (Id,) =
            sqlx::query_as("SELECT channel_id FROM dm_threads WHERE user_a = $1 AND user_b = $2").bind(a).bind(b).fetch_one(&st.db).await?;
        return Ok(Json(DmOpenResp { channel_id }));
    }
    tx.commit().await?;
    st.send_to(u.id, &Event::DmChanged);
    Ok(Json(DmOpenResp { channel_id: channel }))
}

async fn set_block(st: &AppState, who: Id, other: Id, on: bool) -> AppResult<()> {
    let sql = if on {
        "INSERT INTO dm_blocks (blocker, blocked) VALUES ($1, $2) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM dm_blocks WHERE blocker = $1 AND blocked = $2"
    };
    sqlx::query(sql).bind(who).bind(other).execute(&st.db).await?;
    changed(st, who, other);
    Ok(())
}

/// Fixar outra pessoa troca a anterior.
async fn set_pin(st: &AppState, who: Id, other: Id, on: bool) -> AppResult<()> {
    let sql = if on {
        "INSERT INTO dm_pins (user_id, other_id) VALUES ($1, $2) ON CONFLICT (user_id) DO UPDATE SET other_id = $2"
    } else {
        "DELETE FROM dm_pins WHERE user_id = $1 AND other_id = $2"
    };
    sqlx::query(sql).bind(who).bind(other).execute(&st.db).await?;
    st.send_to(who, &Event::DmChanged);
    Ok(())
}

async fn block(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<StatusCode> {
    let other = target(&st, &u, &name).await?;
    set_block(&st, u.id, other.id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unblock(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<StatusCode> {
    let other = target(&st, &u, &name).await?;
    set_block(&st, u.id, other.id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn pin(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<StatusCode> {
    let other = target(&st, &u, &name).await?;
    set_pin(&st, u.id, other.id, true).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unpin(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<StatusCode> {
    let other = target(&st, &u, &name).await?;
    set_pin(&st, u.id, other.id, false).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- aba DM do membro (painel): só bloqueio, fixado e reset. Nunca mensagens. ----------

async fn managed(st: &AppState, actor: &User, username: &str) -> AppResult<User> {
    if actor.role != Role::Owner && !perms_of(st, actor).await?.contains(&Perm::ManageDms) {
        return Err(AppError::Forbidden);
    }
    let member = find_user(st, username).await?;
    if member.id != actor.id && !can_act_on(st, actor, &member).await? {
        return Err(AppError::Forbidden);
    }
    Ok(member)
}

async fn access_of(st: &AppState, actor: &User, member: &User) -> AppResult<DmAccess> {
    let (mode,): (i16,) = sqlx::query_as("SELECT dm_access FROM users WHERE id = $1").bind(member.id).fetch_one(&st.db).await?;
    let allowed = perms_of(st, member).await?.contains(&Perm::DirectMessages);
    let locked = member.id == actor.id || is_supreme(st, member).await?;
    Ok(DmAccess { mode, allowed, locked })
}

async fn access_get(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<Json<DmAccess>> {
    let member = managed(&st, &u, &name).await?;
    Ok(Json(access_of(&st, &u, &member).await?))
}

/// Libera ou bloqueia a DM de uma pessoa, sem precisar de cargo.
async fn access_set(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>, Json(req): Json<DmAccessReq>) -> AppResult<Json<DmAccess>> {
    let member = managed(&st, &u, &name).await?;
    if !(0..=2).contains(&req.mode) {
        return Err(AppError::BadRequest("opção desconhecida"));
    }
    if access_of(&st, &u, &member).await?.locked {
        return Err(AppError::Forbidden);
    }
    // ninguém dá o que não tem
    if req.mode == 1 && u.role != Role::Owner && !perms_of(&st, &u).await?.contains(&Perm::DirectMessages) {
        return Err(AppError::Forbidden);
    }
    sqlx::query("UPDATE users SET dm_access = $2 WHERE id = $1").bind(member.id).bind(req.mode).execute(&st.db).await?;
    let what = ["segue o cargo", "liberada", "bloqueada"][req.mode as usize];
    audit::record(&st, Some(&u), "dm_access", &member.username, what).await;
    // as permissões e as listas de conversa de todo mundo mudam na hora
    roles_changed(&st).await;
    let ids: Vec<(Id,)> = sqlx::query_as("SELECT id FROM users").fetch_all(&st.db).await?;
    for (id,) in ids {
        st.send_to(id, &Event::DmChanged);
    }
    Ok(Json(access_of(&st, &u, &member).await?))
}

/// Mostra todo mundo que pode usar DM, tenha conversado ou não: quem fala com quem não aparece.
async fn admin_list(State(st): State<AppState>, Auth(u): Auth, Path(name): Path<String>) -> AppResult<Json<Vec<DmAdminRow>>> {
    let member = managed(&st, &u, &name).await?;
    let pinned = pinned_of(&st, member.id).await?;
    let mut out = Vec::new();
    for p in people(&st, member.id).await? {
        if !p.usable {
            continue;
        }
        let (blocked, blocked_by_other) = blocks(&st, member.id, p.user.id).await?;
        out.push(DmAdminRow { pinned: pinned == p.user.id, blocked, blocked_by_other, disabled: p.disabled, user: p.user });
    }
    out.sort_by_key(|r| r.disabled);
    Ok(Json(out))
}

async fn admin_set(st: &AppState, actor: &User, name: &str, other: &str, action: &str) -> AppResult<StatusCode> {
    let member = managed(st, actor, name).await?;
    let other = find_user(st, other).await?;
    if other.id == member.id {
        return Err(AppError::BadRequest("escolha outra pessoa"));
    }
    match action {
        "dm_block" => set_block(st, member.id, other.id, true).await?,
        "dm_unblock" => set_block(st, member.id, other.id, false).await?,
        "dm_pin" => set_pin(st, member.id, other.id, true).await?,
        _ => set_pin(st, member.id, other.id, false).await?,
    }
    audit::record(st, Some(actor), action, &member.username, &format!("com @{}", other.username)).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn admin_block(State(st): State<AppState>, Auth(u): Auth, Path((a, b)): Path<(String, String)>) -> AppResult<StatusCode> {
    admin_set(&st, &u, &a, &b, "dm_block").await
}

async fn admin_unblock(State(st): State<AppState>, Auth(u): Auth, Path((a, b)): Path<(String, String)>) -> AppResult<StatusCode> {
    admin_set(&st, &u, &a, &b, "dm_unblock").await
}

async fn admin_pin(State(st): State<AppState>, Auth(u): Auth, Path((a, b)): Path<(String, String)>) -> AppResult<StatusCode> {
    admin_set(&st, &u, &a, &b, "dm_pin").await
}

async fn admin_unpin(State(st): State<AppState>, Auth(u): Auth, Path((a, b)): Path<(String, String)>) -> AppResult<StatusCode> {
    admin_set(&st, &u, &a, &b, "dm_unpin").await
}

/// Apaga de vez mensagens, fotos e anexos da dupla (também da Galeria e da Lixeira) e desfixa.
async fn admin_reset(State(st): State<AppState>, Auth(u): Auth, Path((name, other)): Path<(String, String)>) -> AppResult<StatusCode> {
    let member = managed(&st, &u, &name).await?;
    let other = find_user(&st, &other).await?;
    let (a, b) = (member.id.min(other.id), member.id.max(other.id));
    let thread: Option<(Id,)> =
        sqlx::query_as("SELECT channel_id FROM dm_threads WHERE user_a = $1 AND user_b = $2").bind(a).bind(b).fetch_optional(&st.db).await?;
    let mut tx = st.db.begin().await?;
    if let Some((channel,)) = thread {
        // anexos primeiro: assim o gatilho das mensagens não manda nada para a Lixeira
        sqlx::query("DELETE FROM media WHERE channel_id = $1").bind(channel).execute(&mut *tx).await?;
        sqlx::query("DELETE FROM messages WHERE channel_id = $1").bind(channel).execute(&mut *tx).await?;
        sqlx::query("UPDATE dm_threads SET reset_at = $2 WHERE channel_id = $1").bind(channel).bind(now_ms()).execute(&mut *tx).await?;
    }
    sqlx::query("DELETE FROM dm_pins WHERE (user_id = $1 AND other_id = $2) OR (user_id = $2 AND other_id = $1)")
        .bind(a)
        .bind(b)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    audit::record(&st, Some(&u), "dm_reset", &member.username, &format!("com @{}", other.username)).await;
    changed(&st, a, b);
    Ok(StatusCode::NO_CONTENT)
}

/// Conversa direta não se edita, move, apaga nem recebe regra de acesso: para essas rotas, não existe.
pub async fn refuse(st: &AppState, channel: Id) -> AppResult<()> {
    match pair_of(st, channel).await? {
        Some(_) => Err(AppError::NotFound),
        None => Ok(()),
    }
}

/// Os participantes, para os eventos do canal.
pub fn only(a: Id, b: Id) -> HashSet<Id> {
    [a, b].into_iter().collect()
}
