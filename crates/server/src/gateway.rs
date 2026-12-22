use std::collections::HashSet;
use std::time::{Duration, Instant};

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

/// De quanto em quanto tempo o servidor pergunta "você está aí?" (ping do WebSocket; o app responde sozinho).
const PING_EVERY: Duration = Duration::from_secs(5);
/// Sem nenhuma resposta por este tempo, a conexão morreu sem avisar (app travado, PC desligado, rede caída).
const DEAD_AFTER: Duration = Duration::from_secs(25);
/// Depois que a última conexão cai, quanto se espera antes de tirar a pessoa da call (queda curta de rede).
const VOICE_GRACE: Duration = Duration::from_secs(30);

/// Envia com prazo: numa rede morta o envio fica parado para sempre e a conexão nunca seria encerrada.
async fn send_in_time(sock: &mut WebSocket, msg: WsMsg) -> bool {
    matches!(tokio::time::timeout(DEAD_AFTER, sock.send(msg)).await, Ok(Ok(())))
}

/// A conexão passou do limite sem dar sinal?
fn silent_too_long(since_last: Duration) -> bool {
    since_last >= DEAD_AFTER
}
use crate::auth::{token_hash, user_from_token};

#[derive(Deserialize)]
pub struct GwQuery {
    token: String,
    /// O site diz de onde está ("mobile" / "pc" / "web"); o app de PC não manda nada.
    #[serde(default)]
    p: Option<String>,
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
    let plat = q.p.filter(|p| matches!(p.as_str(), "mobile" | "pc" | "web"));
    Ok(ws.on_upgrade(move |sock| run(st, user, session, ip, plat, sock)))
}

async fn run(st: AppState, user: User, session: Vec<u8>, ip: String, plat: Option<String>, sock: WebSocket) {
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
    let mut registered = None;
    run_inner(&st, &user, &session, plat, sock, became_online, &mut registered).await;
    alive.abort();
    on_close(&st, &user, registered).await;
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
async fn on_close(st: &AppState, user: &User, registered: Option<String>) {
    leave_voice_if_gone(st, user);
    if !st.presence.disconnect(user.id) {
        // continua online por outra conexão: se esta era a do app (ou do site), o ícone pode mudar
        if let Some(now) = registered.and_then(|p| st.presence.drop_platform(user.id, &p)) {
            for g in guild_ids_of(st, user.id).await {
                st.publish(g, None, &Event::PresenceUpdate { user_id: user.id, online: true, platform: now.clone() });
            }
        }
        return;
    }
    if let Some(p) = registered {
        let _ = st.presence.drop_platform(user.id, &p);
    }
    // saiu do app: nada de controle remoto continuar de pé
    crate::remote::drop_user(st, user.id);
    let guilds = guild_ids_of(st, user.id).await;
    for g in guilds {
        st.publish(g, None, &Event::PresenceUpdate { user_id: user.id, online: false, platform: String::new() });
    }
}

/// A voz (LiveKit) é outra conexão: uma queda rápida do gateway não pode tirar a pessoa da
/// lista da call. Espera um pouco; quem continua na call repete isso a cada 8 s. Sem aviso novo,
/// a pessoa saiu (fechou, ou recarregou o site no meio da call) e não pode ficar na lista.
fn leave_voice_if_gone(st: &AppState, user: &User) {
    if st.presence.voice_of(user.id).is_none() {
        return;
    }
    let closed = Instant::now();
    let (st, user) = (st.clone(), user.clone());
    tokio::spawn(async move {
        tokio::time::sleep(VOICE_GRACE).await;
        if st.presence.still_in_voice(user.id, closed) {
            return;
        }
        // a saída conta de quando a conexão caiu, não do fim da espera (prazo dos mudos)
        if let Some(ch) = st.presence.set_voice_at(user.id, None, closed) {
            crate::audit::record(&st, Some(&user), "voice_leave", &crate::api::channel_label(&st, ch).await, "conexão encerrada").await;
            let gid: Option<(i64,)> = sqlx::query_as("SELECT guild_id FROM channels WHERE id = $1")
                .bind(ch)
                .fetch_optional(&st.db)
                .await
                .ok()
                .flatten();
            if let Some((gid,)) = gid {
                st.publish(gid, None, &Event::VoiceUpdate { guild_id: gid, channel_id: None, user: user.clone(), status: Default::default() });
            }
        }
    });
}

async fn run_inner(st: &AppState, user: &User, session: &[u8], plat: Option<String>, mut sock: WebSocket, became_online: bool, registered: &mut Option<String>) {
    // Assina o barramento ANTES de ler as guilds, para não perder MemberJoin no meio.
    let mut rx = st.bus.subscribe();

    let rows: Result<Vec<(i64, String, i64, i64, i64)>, _> = sqlx::query_as(
        "SELECT g.id, g.name, g.owner_id, g.icon_at, g.banner_at FROM guilds g \
         JOIN guild_members m ON m.guild_id = g.id WHERE m.user_id = $1 ORDER BY g.id",
    )
    .bind(user.id)
    .fetch_all(&st.db)
    .await;
    let Ok(rows) = rows else { return };
    let guilds: Vec<Guild> = rows
        .into_iter()
        .map(|(id, name, owner_id, icon_at, banner_at)| Guild { id, name, owner_id, icon_at, banner_at })
        .collect();
    let mut subscribed: HashSet<i64> = guilds.iter().map(|g| g.id).collect();

    // por onde entrou (o site manda o aparelho no login; o app de PC fica sem ícone)
    let device: Option<(Option<String>,)> = sqlx::query_as("SELECT device FROM sessions WHERE token_hash = $1")
        .bind(session)
        .fetch_optional(&st.db)
        .await
        .ok()
        .flatten();
    let platform = plat.unwrap_or_else(|| crate::activity::platform_of_device(device.and_then(|d| d.0).as_deref()));
    let platform = if platform == "app" { String::new() } else { platform };
    let plat_changed = st.presence.set_platform(user.id, &platform);
    *registered = Some(platform.clone());
    if became_online || plat_changed {
        let shown = st.presence.platform_of(user.id);
        for g in &guilds {
            st.publish(g.id, None, &Event::PresenceUpdate { user_id: user.id, online: true, platform: shown.clone() });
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

    let mut beat = tokio::time::interval(PING_EVERY);
    beat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut last_heard = Instant::now();
    loop {
        tokio::select! {
            _ = beat.tick() => {
                if silent_too_long(last_heard.elapsed()) {
                    return;
                }
                if !send_in_time(&mut sock, WsMsg::Ping(Default::default())).await {
                    return;
                }
            },
            ev = rx.recv() => match ev {
                Ok(out) => {
                    if let Some(k) = out.to_user {
                        let meant = out.only_session.as_deref().is_none_or(|s| s == session);
                        if k == user.id && meant && out.keep_session.as_deref() != Some(session) {
                            let sent = send_in_time(&mut sock, WsMsg::Binary(out.bytes.clone().into())).await;
                            if out.close || !sent {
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
                        && !send_in_time(&mut sock, WsMsg::Binary(out.bytes.clone().into())).await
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
                // inclui a resposta ao ping: qualquer sinal conta como "estou aqui"
                Some(Ok(_)) => last_heard = Instant::now(),
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn queda_curta_nao_derruba_e_os_prazos_cabem_em_um_minuto() {
        assert!(!silent_too_long(Duration::from_secs(10)), "alguns segundos sem sinal: continua");
        assert!(!silent_too_long(DEAD_AFTER - Duration::from_millis(1)));
        assert!(silent_too_long(DEAD_AFTER));
        // várias perguntas sem resposta antes de desistir
        assert!(DEAD_AFTER >= PING_EVERY * 4);
        // sumiu sem avisar: no pior caso sai da call em cerca de um minuto
        assert!(DEAD_AFTER + PING_EVERY + VOICE_GRACE <= Duration::from_secs(60));
    }
}
