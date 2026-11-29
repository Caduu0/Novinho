//! "Dispositivos conectados" (página Segurança): as sessões ativas da própria conta, com o botão de
//! encerrar uma ou todas as outras. Encerrar faz o app daquele aparelho voltar para a tela de login.

use std::thread;

use chrono::TimeZone;
use novinho_client_core::Api;
use novinho_proto::SessionInfo;
use slint::ComponentHandle;

use crate::{model, Ctx, DeviceRow, MainWindow, Security};

fn started(ms: i64) -> String {
    chrono::Local.timestamp_millis_opt(ms).single().map(|t| t.format("%d/%m/%Y, %H:%M").to_string()).unwrap_or_default()
}

/// "ativo agora há pouco", "ativo há 5 min", "ativo há 3 h", "ativo anteontem", "ativo há 3 dias".
fn active(now: i64, then: i64) -> String {
    let min = (now - then).max(0) / 60_000;
    match min {
        0..=2 => "ativo agora há pouco".into(),
        3..=59 => format!("ativo há {min} min"),
        60..=1439 => format!("ativo há {} h", min / 60),
        1440..=2879 => "ativo ontem".into(),
        2880..=4319 => "ativo anteontem".into(),
        _ => format!("ativo há {} dias", min / 1440),
    }
}

fn name_of(s: &SessionInfo) -> String {
    if s.device.is_empty() {
        // ainda não foi usado depois da atualização, ou é um app antigo (que não diz o nome)
        "Aparelho não identificado".into()
    } else {
        s.device.clone()
    }
}

/// Linha de baixo: endereço, última atividade e quando começou.
fn details(s: &SessionInfo, now: i64) -> String {
    let mut parts = Vec::new();
    if !s.ip.is_empty() {
        parts.push(s.ip.clone());
    }
    if s.current {
        parts.push("ativo agora há pouco".into());
    } else if let Some(seen) = s.last_seen {
        parts.push(active(now, seen));
    }
    parts.push(format!("iniciado em {}", started(s.created_at)));
    parts.join(" · ")
}

/// Busca a lista no servidor e mostra (chamar de uma thread).
fn load(c: &Ctx, api: &Api) {
    let result = api.sessions();
    let ctx = c.clone();
    let token = api.token.clone();
    let _ = c.ui.upgrade_in_event_loop(move |w| {
        // a conta mudou enquanto a resposta vinha: os aparelhos de uma não aparecem na outra
        if ctx.api().and_then(|a| a.token) != token {
            return;
        }
        let s = w.global::<Security>();
        match result {
            Ok(list) => {
                let now = chrono::Utc::now().timestamp_millis();
                let others = list.iter().filter(|d| !d.current).count();
                let rows: Vec<DeviceRow> = list
                    .iter()
                    .map(|d| DeviceRow {
                        id: d.id.to_string().into(),
                        name: name_of(d).into(),
                        details: details(d, now).into(),
                        current: d.current,
                        remember: d.remember,
                    })
                    .collect();
                s.set_devices(model(rows));
                s.set_other_devices(others as i32);
                s.set_devices_note("".into());
            }
            Err(e) => {
                s.set_devices(model(Vec::<DeviceRow>::new()));
                s.set_other_devices(0);
                s.set_devices_note(format!("Não consegui carregar os aparelhos ({e}).").into());
            }
        }
    });
}

pub(crate) fn reset_ui(w: &MainWindow) {
    let s = w.global::<Security>();
    s.set_devices(model(Vec::<DeviceRow>::new()));
    s.set_other_devices(0);
    s.set_devices_note("Consultando…".into());
    s.set_end_id("".into());
}

/// A página Segurança abriu (ou pediu para atualizar).
pub(crate) fn refresh(c: &Ctx) {
    let Some(api) = c.api() else { return };
    let c = c.clone();
    thread::spawn(move || load(&c, &api));
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let s = window.global::<Security>();
    let c = ctx.clone();
    s.on_load_devices(move || refresh(&c));
    let c = ctx.clone();
    // "*" = todos os outros
    s.on_end_device(move |id| {
        let Some(api) = c.api() else { return };
        let (c, id) = (c.clone(), id.to_string());
        thread::spawn(move || {
            let done = if id == "*" {
                api.end_other_sessions().map(|_| "Os outros aparelhos foram desconectados.")
            } else {
                match id.parse() {
                    Ok(id) => api.end_session(id).map(|_| "Aparelho desconectado."),
                    Err(_) => return,
                }
            };
            match done {
                Ok(msg) => c.toast(true, msg),
                Err(e) => c.toast(false, e),
            }
            load(&c, &api);
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(device: &str, ip: &str, last_seen: Option<i64>, current: bool) -> SessionInfo {
        SessionInfo { id: 1, device: device.into(), ip: ip.into(), created_at: 0, last_seen, remember: true, current }
    }

    #[test]
    fn ultima_atividade_em_palavras() {
        let min = 60_000;
        for (ago, text) in [(0, "ativo agora há pouco"), (2, "ativo agora há pouco"), (5, "ativo há 5 min"), (125, "ativo há 2 h"), (1500, "ativo ontem"), (3000, "ativo anteontem"), (4400, "ativo há 3 dias")] {
            assert_eq!(active(10_000 * min, (10_000 - ago) * min), text);
        }
    }

    #[test]
    fn linha_do_aparelho() {
        let now = 600_000;
        let old = session("", "", None, false);
        assert_eq!(name_of(&old), "Aparelho não identificado");
        assert!(details(&old, now).starts_with("iniciado em "));
        let other = session("Novinho no Windows - PC", "10.0.0.2", Some(0), false);
        assert!(details(&other, now).starts_with("10.0.0.2 · ativo há 10 min · iniciado em "));
        assert!(details(&session("x", "1.1.1.1", Some(0), true), now).contains("ativo agora"));
    }
}
