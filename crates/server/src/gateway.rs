use std::collections::HashSet;

use axum::{
    extract::{
        ws::{Message as WsMsg, WebSocket, WebSocketUpgrade},
        Query, State,
    },
    response::Response,
};
use novinho_proto::{Event, Guild, User};
use serde::Deserialize;
use tokio::sync::broadcast::error::RecvError;

use crate::app::{AppResult, AppState};
use crate::auth::user_from_token;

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
    ws: WebSocketUpgrade,
) -> AppResult<Response> {
    let user = user_from_token(&st, &q.token).await?;
    Ok(ws.on_upgrade(move |sock| run(st, user, sock)))
}

async fn run(st: AppState, user: User, mut sock: WebSocket) {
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

    let ready = Event::Ready { user: user.clone(), guilds, online: Vec::new() };
    let Ok(bytes) = rmp_serde::to_vec_named(&ready) else { return };
    if sock.send(WsMsg::Binary(bytes.into())).await.is_err() {
        return;
    }

    loop {
        tokio::select! {
            ev = rx.recv() => match ev {
                Ok(out) => {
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
