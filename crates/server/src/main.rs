mod activity;
mod api;
mod app;
mod audit;
mod backup;
mod extras;
mod auth;
mod gateway;
mod health;
mod improvements;
mod look;
mod dm;
mod limits;
mod mail;
mod media;
mod mfa;
mod passkey;
mod msgx;

mod notify;
mod presence;
mod remote;
mod sessions;
mod site;
mod webapp;

use std::sync::Arc;

use app::{now_ms, AppState, Ids};
use axum::{routing::get, Router};
use sqlx::postgres::PgPoolOptions;
use tokio::sync::broadcast;

#[tokio::main]
async fn main() {
    let db_url = std::env::var("DATABASE_URL").expect("DATABASE_URL não definida");
    let addr = std::env::var("BIND").unwrap_or_else(|_| "0.0.0.0:8080".into());

    let db = PgPoolOptions::new()
        .max_connections(10)
        .connect(&db_url)
        .await
        .expect("conectar ao Postgres");
    sqlx::migrate!("./migrations")
        .run(&db)
        .await
        .expect("migrations");

    // Convite inicial (só vale enquanto não existir nenhum usuário).
    if let Some(code) = std::env::var("BOOTSTRAP_INVITE").ok().filter(|c| c.trim().len() >= 8) {
        sqlx::query(
            "INSERT INTO invites (code, uses_left, created_at) \
             SELECT $1, 1, $2 WHERE NOT EXISTS (SELECT 1 FROM users) \
             ON CONFLICT DO NOTHING",
        )
        .bind(code)
        .bind(now_ms())
        .execute(&db)
        .await
        .expect("convite inicial");
    }

    let (bus, _) = broadcast::channel(4096);
    let livekit = match (
        std::env::var("LIVEKIT_URL"),
        std::env::var("LIVEKIT_API_KEY"),
        std::env::var("LIVEKIT_API_SECRET"),
    ) {
        (Ok(url), Ok(api_key), Ok(api_secret)) => Some(Arc::new(app::LiveKitCfg { url, api_key, api_secret })),
        _ => {
            eprintln!("LiveKit não configurado: voz indisponível");
            None
        }
    };
    let mailer = mail::Mailer::from_env().map(Arc::new);
    if mailer.is_none() {
        eprintln!("SMTP não configurado: sem envio de e-mail (convite só por link; sem 'esqueci a senha')");
    }
    let public_url = std::env::var("PUBLIC_URL")
        .unwrap_or_else(|_| format!("http://{}", addr.replace("0.0.0.0", "127.0.0.1")))
        .trim_end_matches('/')
        .to_string();
    let state = AppState {
        logins: Default::default(),
        mails: Default::default(),

        livekit,

        mailer,
        public_url,
        db,
        ids: Arc::new(Ids::default()),
        bus,
        presence: Arc::new(presence::Presence::default()),
    };

    health::started();
    spawn_health_watch(state.clone());
    spawn_temp_accounts(state.clone());
    activity::spawn(state.clone());

    // quem não tem VIP não fica com moldura salva de antes
    api::strip_vip_frames(&state).await;
    let app = Router::new()
        .merge(api::router())
        .merge(remote::router())
        .merge(passkey::router())
        .route("/gateway", get(gateway::gateway))
        .merge(webapp::router())
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(&addr).await.expect("bind");
    println!("novinho-server ouvindo em {addr}");
    axum::serve(listener, app.into_make_service_with_connect_info::<std::net::SocketAddr>()).await.expect("serve");
}

/// Apaga as contas criadas por convite temporário quando o tempo delas acaba.
fn spawn_temp_accounts(st: AppState) {
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(60)).await;
            let due: Vec<(i64, String, String)> =
                sqlx::query_as("SELECT id, role, username FROM users WHERE expires_at IS NOT NULL AND expires_at <= $1 AND role = 'member'")
                    .bind(app::now_ms())
                    .fetch_all(&st.db)
                    .await
                    .unwrap_or_default();
            let n = due.len();
            health::beat("temp", if n == 0 { "Nenhuma conta vencida.".to_string() } else { format!("{n} conta(s) vencida(s) tratada(s).") });
            for (id, role, name) in due {
                match api::remove_user(&st, id, novinho_proto::Role::parse(&role)).await {
                    Ok(()) => audit::record(&st, None, "user_delete", &name, "Conta temporária: o tempo acabou").await,
                    Err(_) => {
                        // não dá para apagar (ex.: conta suprema): deixa de ser temporária
                        let _ = sqlx::query("UPDATE users SET expires_at = NULL WHERE id = $1").bind(id).execute(&st.db).await;
                    }
                }
            }
        }
    });
}

/// Vigia o banco de dados: se ficar fora do ar por mais de 2 minutos, os donos recebem um e-mail
/// quando ele voltar contando o que aconteceu (sem banco não dá para achar os e-mails na hora da queda).
fn spawn_health_watch(st: AppState) {
    tokio::spawn(async move {
        let mut down_since: Option<i64> = None;
        loop {
            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
            let ok = sqlx::query("SELECT 1").execute(&st.db).await.is_ok();
            if ok {
                health::beat("db", "O banco respondeu.");
            }
            match (ok, down_since) {
                (false, None) => down_since = Some(app::now_ms()),
                (true, Some(since)) => {
                    down_since = None;
                    let mins = (app::now_ms() - since) / 60_000;
                    if mins >= 2 {
                        let text = format!("O banco de dados do servidor ficou fora do ar por cerca de {mins} minutos e já voltou. Confira se está tudo certo.");
                        let rows: Vec<(String,)> = sqlx::query_as("SELECT email FROM users WHERE role = 'owner' AND NOT disabled AND email IS NOT NULL AND system_notify")
                            .fetch_all(&st.db)
                            .await
                            .unwrap_or_default();
                        for (to,) in rows {
                            notify::send_to(&st, to, "O servidor teve um problema", &text);
                        }
                    }
                }
                _ => {}
            }
        }
    });
}
