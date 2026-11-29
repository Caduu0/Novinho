use std::collections::HashSet;

use axum::{
    extract::{
        ws::{Message as WsMsg, WebSocket, WebSocketUpgrade},
        ConnectInfo, Query, State,
    },
    response::Response,
};
use novinho_proto::{Event, Guild, Id, User};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

use crate::app::{AppResult, AppState};
use crate::auth::{token_hash, user_from_token};

#[derive(Deserialize)]
pub struct GwQuery {
    token: String,
}

/// GET /gateway?token=... (upgrade WebSocket; frames binários MessagePack).
/// O token vai na query porque o handshake WS do navegador/cliente simples não
/// manda headers custom; o tráfego é sempre WSS atrás do Traefik.
pub async fn gateway(
    State(st): State<AppState>,
    Query(q): Query<GwQuery>,
    ConnectInfo(peer): ConnectInfo<std::net::SocketAddr>,
    headers: axum::http::HeaderMap,
    ws: WebSocketUpgrade,
) -> AppResult<Response> {
    let user = user_from_token(&st, &q.token).await?;
    let session = token_hash(&q.token);
    let ip = crate::api::client_ip(&headers, peer);
    Ok(ws.on_upgrade(move |sock| run(st, user, session, ip, sock)))
}

async fn run(st: AppState, user: User, session: Vec<u8>, ip: String, sock: WebSocket) {
    let became_online = st.presence.connect(user.id);
    // com o app aberto e parado, o aparelho continua "ativo" na lista de dispositivos
    let alive = {
        let (db, session) = (st.db.clone(), session.clone());
        tokio::spawn(async move {
            loop {
                let _ = crate::sessions::touch(&db, &session, Some(&ip), None, crate::app::now_ms()).await;
                tokio::time::sleep(std::time::Duration::from_millis(crate::sessions::TOUCH_EVERY_MS as u64 + 1000)).await;
            }
        })
    };
    run_inner(&st, &user, &session, sock, became_online).await;
    alive.abort();
    on_close(&st, &user).await;
}

async fn guild_ids_of(st: &AppState, user_id: Id) -> Vec<Id> {
    sqlx::query_as::<_, (i64,)>("SELECT guild_id FROM guild_members WHERE user_id = $1")
        .bind(user_id)
        .fetch_all(&st.db)
        .await
        .map(|r| r.into_iter().map(|(g,)| g).collect())
        .unwrap_or_default()
}

/// Conexão fechou: se foi a última, o usuário fica offline e sai da voz.
async fn on_close(st: &AppState, user: &User) {
    if !st.presence.disconnect(user.id) {
        return;
    }
    let guilds = guild_ids_of(st, user.id).await;
    for g in guilds {
        st.publish(g, None, &Event::PresenceUpdate { user_id: user.id, online: false });
    }
    // A voz (LiveKit) é outra conexão: uma queda rápida do gateway não pode tirar a pessoa da
    // lista da call. Espera um pouco; se ela reconectou, o cliente reafirma onde está.
    let (st, user) = (st.clone(), user.clone());
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(30)).await;
        if st.presence.online_ids().contains(&user.id) {
            return;
        }
        if let Some(ch) = st.presence.set_voice(user.id, None) {
            crate::audit::record(&st, Some(&user), "voice_leave", &crate::api::channel_label(&st, ch).await, "conexão encerrada").await;
            let gid: Option<(i64,)> = sqlx::query_as("SELECT guild_id FROM channels WHERE id = $1")
                .bind(ch)
                .fetch_optional(&st.db)
                .await
                .ok()
                .flatten();
            if let Some((gid,)) = gid {
                st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: None, user: user.clone() });
            }
        }
    });
}

async fn run_inner(st: &AppState, user: &User, session: &[u8], mut sock: WebSocket, became_online: bool) {
    // Assina o barramento ANTES de ler as guilds, para não perder MemberJoin no meio.
    let mut rx = st.bus.subscribe();

    let rows: Result<Vec<(i64, String, i64)>, _> = sqlx::query_as(
        "SELECT g.id, g.name, g.owner_id FROM guilds g \
         JOIN guild_members m ON m.guild_id = g.id WHERE m.user_id = $1 ORDER BY g.id",
    )
    .bind(user.id)
    .fetch_all(&st.db)
    .await;
    let Ok(rows) = rows else { return };
    let guilds: Vec<Guild> = rows
        .into_iter()
        .map(|(id, name, owner_id)| Guild { id, name, owner_id })
        .collect();
    let mut subscribed: HashSet<i64> = guilds.iter().map(|g| g.id).collect();

    if became_online {
        for g in &guilds {
            st.publish(g.id, None, &Event::PresenceUpdate { user_id: user.id, online: true });
        }
    }
    let gids: Vec<i64> = guilds.iter().map(|g| g.id).collect();
    let peers: Vec<(i64,)> = sqlx::query_as("SELECT DISTINCT user_id FROM guild_members WHERE guild_id = ANY($1)")
        .bind(&gids)
        .fetch_all(&st.db)
        .await
        .unwrap_or_default();
    let online_now = st.presence.online_ids();
    let online: Vec<Id> = peers.into_iter().map(|(u,)| u).filter(|u| online_now.contains(u)).collect();

    let ready = Event::Ready { user: user.clone(), guilds, online };
    let Ok(bytes) = rmp_serde::to_vec_named(&ready) else { return };
    if sock.send(WsMsg::Binary(bytes.into())).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(out) => {
                    if let Some(k) = out.to_user {
                        let meant = out.only_session.as_deref().is_none_or(|s| s == session);
                        if k == user.id && meant && out.keep_session.as_deref() != Some(session) {
                            let sent = sock.send(WsMsg::Binary(out.bytes.clone().into())).await;
                            if out.close || sent.is_err() {
                                return;
                            }
                        }
                        continue;
                    }
                    if let Some(set) = &out.only_users {
                        if !set.contains(&user.id) {
                            continue;
                        }
                    }
                    if out.joined_user == Some(user.id) {
                        subscribed.insert(out.guild_id);
                    }
                    if subscribed.contains(&out.guild_id)
                        && sock.send(WsMsg::Binary(out.bytes.clone().into())).await.is_err()
                    {
                        return;
                    }
                }
                // Cliente lento: fecha para ele reconectar e ressincronizar via REST.
                Err(RecvError::Lagged(_)) => return,
                Err(RecvError::Closed) => return,
            },
            msg = sock.recv() => match msg {
                Some(Ok(WsMsg::Close(_))) | None | Some(Err(_)) => return,
                Some(Ok(_)) => {} // ping/pong tratados pelo axum; resto ignorado
            },
        }
    }
}
