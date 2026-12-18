//! Acesso remoto: o servidor só apresenta um PC ao outro. Só pede quem tem a permissão e está na
//! mesma call; o outro escolhe o que liberar, recebe uma senha de 4 números e fala na call. Com a
//! senha certa, as chaves de uma sala do LiveKit são entregues só para os dois. Tudo em memória:
//! reiniciar o servidor derruba os pedidos.

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

use axum::{
    extract::{Path, State},
    http::StatusCode,
    routing::{get, post, put},
    Json, Router,
};
use novinho_proto::*;
use rand::Rng;

use crate::{
    app::{now_ms, AppError, AppResult, AppState},
    audit,
    auth::Auth,
};

/// Quanto o pedido espera o "Permitir".
const ASK_MS: i64 = 60_000;
/// Quanto a senha vale depois do "Permitir".
const PIN_MS: i64 = 120_000;
/// Senhas erradas que derrubam o pedido (são só 4 números).
const MAX_WRONG: u32 = 3;
/// Pedidos que cada pessoa pode fazer a cada 10 minutos.
const MAX_TRIES: usize = 10;
const TRY_MS: i64 = 10 * 60_000;

#[derive(Debug, Clone)]
struct Link {
    host: Id,
    guest: Id,
    host_name: String,
    guest_name: String,
    /// Quando pediu; depois do "Permitir", quando a senha nasceu.
    since: i64,
    /// Existe depois do "Permitir".
    pin: Option<String>,
    wrong: u32,
    /// Senha conferida: o acesso está valendo.
    live: bool,
}

#[derive(Debug, PartialEq)]
enum PinFail {
    /// Não há pedido esperando senha (venceu, foi cancelado ou não é seu).
    Gone,
    Wrong,
    /// Errou demais: o pedido caiu.
    Dead,
}

#[derive(Default)]
struct Book {
    links: HashMap<Id, Link>,
    tries: HashMap<Id, Vec<i64>>,
}

impl Book {
    fn clean(&mut self, now: i64) {
        self.links.retain(|_, l| l.live || now - l.since < if l.pin.is_some() { PIN_MS } else { ASK_MS });
    }

    fn remove_where(&mut self, f: impl Fn(&Link) -> bool) -> Vec<(Id, Link)> {
        let ids: Vec<Id> = self.links.iter().filter(|(_, l)| f(l)).map(|(id, _)| *id).collect();
        ids.into_iter().filter_map(|id| self.links.remove(&id).map(|l| (id, l))).collect()
    }

    /// Guarda o pedido. O anterior de quem pede (ainda sem acesso) deixa de valer e é devolvido.
    #[allow(clippy::too_many_arguments)]
    fn ask(&mut self, id: Id, host: Id, guest: Id, host_name: String, guest_name: String, now: i64) -> Result<Vec<(Id, Link)>, &'static str> {
        self.clean(now);
        let tries = self.tries.entry(guest).or_default();
        tries.retain(|t| now - t < TRY_MS);
        if tries.len() >= MAX_TRIES {
            return Err("muitos pedidos: espere alguns minutos");
        }
        tries.push(now);
        let old = self.remove_where(|l| l.guest == guest && !l.live);
        self.links.insert(id, Link { host, guest, host_name, guest_name, since: now, pin: None, wrong: 0, live: false });
        Ok(old)
    }

    /// "Permitir" (cria a senha) ou "Recusar" (apaga o pedido), só pelo dono do PC.
    fn answer(&mut self, id: Id, host: Id, allow: bool, now: i64) -> Option<Link> {
        self.clean(now);
        let l = self.links.get_mut(&id).filter(|l| l.host == host && l.pin.is_none() && !l.live)?;
        if !allow {
            return self.links.remove(&id);
        }
        l.pin = Some(format!("{:04}", rand::thread_rng().gen_range(0..10_000)));
        l.since = now;
        Some(l.clone())
    }

    /// Confere a senha digitada por quem pediu.
    fn check(&mut self, id: Id, guest: Id, pin: &str, now: i64) -> (Result<(), PinFail>, Option<Link>) {
        self.clean(now);
        let Some(l) = self.links.get_mut(&id).filter(|l| l.guest == guest && l.pin.is_some() && !l.live) else { return (Err(PinFail::Gone), None) };
        if l.pin.as_deref() == Some(pin) {
            l.live = true;
            return (Ok(()), Some(l.clone()));
        }
        l.wrong += 1;
        if l.wrong >= MAX_WRONG {
            return (Err(PinFail::Dead), self.links.remove(&id));
        }
        (Err(PinFail::Wrong), None)
    }
}

static BOOK: LazyLock<Mutex<Book>> = LazyLock::new(Default::default);

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/remote/access", get(my_access))
        .route("/remote/requests", post(request))
        .route("/remote/sessions/{id}/answer", post(answer))
        .route("/remote/sessions/{id}/pin", post(enter_pin))
        .route("/remote/sessions/{id}/end", post(end))
        .route("/admin/users/{username}/remote", put(set_access))
}

/// O dono sempre pode; os outros, só se ele liberou.
pub(crate) async fn allowed(st: &AppState, u: &User) -> AppResult<bool> {
    if u.role == Role::Owner || crate::api::is_supreme(st, u).await? {
        return Ok(true);
    }
    let (on,): (bool,) = sqlx::query_as("SELECT remote_access FROM users WHERE id = $1").bind(u.id).fetch_one(&st.db).await?;
    // a liberação individual (dono) ou a permissão do cargo
    Ok(on || crate::api::perms_of(st, u).await?.contains(&novinho_proto::Perm::RemoteAccess))
}

async fn require_access(st: &AppState, u: &User) -> AppResult<()> {
    if allowed(st, u).await? {
        Ok(())
    } else {
        Err(AppError::Forbidden)
    }
}

async fn my_access(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<RemoteAccess>> {
    Ok(Json(RemoteAccess { allowed: allowed(&st, &u).await? }))
}

/// Só o dono libera (ou bloqueia) alguém.
async fn set_access(State(st): State<AppState>, Auth(u): Auth, Path(username): Path<String>, Json(req): Json<RemoteAccess>) -> AppResult<StatusCode> {
    if u.role != Role::Owner {
        return Err(AppError::Forbidden);
    }
    let row: Option<(i64, String)> = sqlx::query_as("UPDATE users SET remote_access = $2 WHERE lower(username) = lower($1) RETURNING id, username")
        .bind(&username)
        .bind(req.allowed)
        .fetch_optional(&st.db)
        .await?;
    let Some((id, name)) = row else { return Err(AppError::NotFound) };
    let what = if req.allowed { "Liberado" } else { "Bloqueado" };
    audit::record(&st, Some(&u), "remote_access", &name, what).await;
    if !req.allowed {
        drop_requests(&st, id);
    }
    // o botão aparece ou some na hora no app da pessoa
    st.send_to(id, &Event::RemoteAccessChanged);
    Ok(StatusCode::NO_CONTENT)
}

/// Os dois precisam estar na mesma call.
fn same_call(st: &AppState, a: Id, b: Id) -> bool {
    st.presence.voice_of(a).is_some_and(|c| st.presence.voice_of(b) == Some(c))
}

const OUT_OF_CALL: &str = "vocês precisam estar na mesma call";

async fn request(State(st): State<AppState>, Auth(u): Auth, Json(req): Json<RemoteRequestReq>) -> AppResult<Json<RemoteConnectResp>> {
    require_access(&st, &u).await?;
    if st.livekit.is_none() {
        return Err(AppError::Unavailable("acesso remoto indisponível neste servidor"));
    }
    let row: Option<(i64, String)> = sqlx::query_as("SELECT id, display_name FROM users WHERE lower(username) = lower($1)")
        .bind(&req.username)
        .fetch_optional(&st.db)
        .await?;
    let Some((host, host_name)) = row else { return Err(AppError::NotFound) };
    if host == u.id {
        return Err(AppError::BadRequest("esse é o seu próprio usuário"));
    }
    if !same_call(&st, u.id, host) {
        return Err(AppError::BadRequest(OUT_OF_CALL));
    }
    let session = st.ids.next();
    let old = BOOK
        .lock()
        .unwrap()
        .ask(session, host, u.id, host_name.clone(), u.display_name.clone(), now_ms())
        .map_err(AppError::BadRequest)?;
    for (id, link) in old {
        over(&st, id, &link).await;
    }
    st.send_to(host, &Event::RemoteRequest { session, from_name: u.display_name.clone() });
    Ok(Json(RemoteConnectResp { session, host_name }))
}

async fn answer(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>, Json(req): Json<RemoteAnswerReq>) -> AppResult<Json<RemotePin>> {
    let Some(link) = BOOK.lock().unwrap().answer(id, u.id, req.allow, now_ms()) else { return Err(AppError::NotFound) };
    if req.allow {
        st.send_to(link.guest, &Event::RemotePinWanted { session: id });
    } else {
        st.send_to(link.guest, &Event::RemoteAnswer { session: id, accepted: false, url: String::new(), token: String::new() });
    }
    Ok(Json(RemotePin { pin: link.pin.unwrap_or_default() }))
}

async fn enter_pin(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>, Json(req): Json<RemotePin>) -> AppResult<Json<RemoteAnswerResp>> {
    require_access(&st, &u).await?;
    let Some(lk) = st.livekit.clone() else { return Err(AppError::Unavailable("acesso remoto indisponível neste servidor")) };
    let host = BOOK.lock().unwrap().links.get(&id).filter(|l| l.guest == u.id).map(|l| l.host);
    if host.is_some_and(|h| !same_call(&st, u.id, h)) {
        return Err(AppError::BadRequest(OUT_OF_CALL));
    }
    let digits: String = req.pin.chars().filter(char::is_ascii_digit).collect();
    let (res, link) = BOOK.lock().unwrap().check(id, u.id, &digits, now_ms());
    match (res, link) {
        (Ok(()), Some(link)) => {
            let room = format!("remote-{id}");
            let host = crate::api::livekit_token(&lk, &room, link.host, &link.host_name)?;
            let guest = crate::api::livekit_token(&lk, &room, link.guest, &link.guest_name)?;
            st.send_to(link.host, &Event::RemoteAnswer { session: id, accepted: true, url: lk.url.clone(), token: host });
            audit::record(&st, Some(&u), "remote_start", &link.guest_name, &format!("{} passou a controlar o PC de {}", link.guest_name, link.host_name)).await;
            Ok(Json(RemoteAnswerResp { url: lk.url.clone(), token: guest }))
        }
        (Err(PinFail::Dead), Some(link)) => {
            over(&st, id, &link).await;
            Err(AppError::BadRequest("senha errada 3 vezes: pedido cancelado"))
        }
        (Err(PinFail::Wrong), _) => Err(AppError::BadRequest("senha errada: confira e tente de novo")),
        _ => Err(AppError::BadRequest("o pedido venceu ou foi cancelado")),
    }
}

async fn end(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<StatusCode> {
    let link = {
        let mut book = BOOK.lock().unwrap();
        match book.links.get(&id) {
            Some(l) if l.host == u.id || l.guest == u.id => book.links.remove(&id),
            _ => None,
        }
    };
    if let Some(l) = link {
        over(&st, id, &l).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn over(st: &AppState, session: Id, l: &Link) {
    for user in [l.host, l.guest] {
        st.send_to(user, &Event::RemoteEnded { session });
    }
    if l.live {
        audit::record(st, None, "remote_end", &l.guest_name, &format!("Encerrado o controle do PC de {}", l.host_name)).await;
    }
}

fn drop_links(st: &AppState, gone: Vec<(Id, Link)>) {
    if gone.is_empty() {
        return;
    }
    let st = st.clone();
    tokio::spawn(async move {
        for (id, link) in gone {
            over(&st, id, &link).await;
        }
    });
}

/// Saiu do app: tudo dessa pessoa acaba.
pub(crate) fn drop_user(st: &AppState, user: Id) {
    let gone = BOOK.lock().unwrap().remove_where(|l| l.host == user || l.guest == user);
    drop_links(st, gone);
}

/// Perdeu a permissão: acaba o que ele pediu (o que aceitou dos outros continua).
fn drop_requests(st: &AppState, user: Id) {
    let gone = BOOK.lock().unwrap().remove_where(|l| l.guest == user);
    drop_links(st, gone);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(b: &mut Book, id: Id, now: i64) -> Vec<(Id, Link)> {
        b.ask(id, 1, 2, "ana".into(), "cadu".into(), now).unwrap()
    }

    #[test]
    fn senha_so_depois_do_permitir_e_vence() {
        let mut b = Book::default();
        ask(&mut b, 10, 0);
        assert_eq!(b.check(10, 2, "0000", 1).0, Err(PinFail::Gone), "sem Permitir não há senha");
        assert!(b.answer(10, 2, true, 1).is_none(), "só o dono do PC responde");
        let pin = b.answer(10, 1, true, 1).unwrap().pin.unwrap();
        assert_eq!(pin.len(), 4);
        assert_eq!(b.check(10, 3, &pin, 2).0, Err(PinFail::Gone), "outra pessoa não usa");
        assert_eq!(b.check(10, 2, &pin, 2).0, Ok(()));
        assert_eq!(b.check(10, 2, &pin, 3).0, Err(PinFail::Gone), "vale um acesso");
        ask(&mut b, 11, 0);
        let pin = b.answer(11, 1, true, 0).unwrap().pin.unwrap();
        assert_eq!(b.check(11, 2, &pin, PIN_MS + 1).0, Err(PinFail::Gone));
    }

    #[test]
    fn tres_senhas_erradas_cancelam() {
        let mut b = Book::default();
        ask(&mut b, 10, 0);
        let pin = b.answer(10, 1, true, 0).unwrap().pin.unwrap();
        let wrong = if pin == "0000" { "0001" } else { "0000" };
        assert_eq!(b.check(10, 2, wrong, 1).0, Err(PinFail::Wrong));
        assert_eq!(b.check(10, 2, wrong, 2).0, Err(PinFail::Wrong));
        assert_eq!(b.check(10, 2, wrong, 3).0, Err(PinFail::Dead));
        assert_eq!(b.check(10, 2, &pin, 4).0, Err(PinFail::Gone));
    }

    #[test]
    fn recusar_vencer_e_pedir_de_novo() {
        let mut b = Book::default();
        ask(&mut b, 10, 0);
        assert!(b.answer(10, 1, false, 0).is_some());
        assert!(b.answer(10, 1, true, 0).is_none());
        ask(&mut b, 11, 0);
        assert!(b.answer(11, 1, true, ASK_MS + 1).is_none(), "pedido sem resposta vence");
        ask(&mut b, 12, 0);
        let old = ask(&mut b, 13, 1);
        assert_eq!(old.iter().map(|l| l.0).collect::<Vec<_>>(), [12]);
    }

    #[test]
    fn limite_de_pedidos() {
        let mut b = Book::default();
        for t in 0..MAX_TRIES as i64 {
            ask(&mut b, t, t);
        }
        assert!(b.ask(99, 1, 2, String::new(), String::new(), 20).is_err());
        assert!(b.ask(99, 1, 2, String::new(), String::new(), TRY_MS + 20).is_ok());
    }
}
