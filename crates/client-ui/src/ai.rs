//! Janela do assistente de IA: liga a tela ao `client_core::agent`.
use std::{
    sync::{mpsc, Mutex},
    thread,
};

use novinho_client_core::{agent, agent::Value, secret};
use slint::{ComponentHandle, Model};

use super::*;

#[derive(Default)]
struct Chat {
    history: Vec<Value>,
    /// Muda a cada conversa nova: a resposta de uma antiga é descartada.
    round: u64,
    /// Quem está esperando o clique de "Enviar" ou "Cancelar".
    waiting: Option<mpsc::Sender<bool>>,
}

static CHAT: Mutex<Chat> = Mutex::new(Chat { history: Vec::new(), round: 0, waiting: None });

fn key(ctx: &Ctx) -> Option<String> {
    let saved = ctx.prefs.lock().unwrap().ai_key.clone();
    String::from_utf8(secret::unprotect(&secret::from_hex(&saved)?)?).ok().filter(|k| !k.is_empty())
}

fn when(ms: i64) -> String {
    improve::format_local(ms, "%d/%m/%Y %H:%M")
}


fn push(w: &MainWindow, mine: bool, text: &str) {
    let ai = w.global::<Ai>();
    let mut lines: Vec<AiLine> = ai.get_lines().iter().collect();
    lines.push(AiLine { mine, text: text.into() });
    ai.set_lines(model(lines));
}

/// Conversa nova (também ao trocar de modelo, de chave ou sair da conta).
pub fn reset(w: &MainWindow) {
    {
        let mut chat = CHAT.lock().unwrap();
        chat.history.clear();
        chat.round += 1;
        // soltar o canal responde "não" a um envio pendente
        chat.waiting = None;
    }
    let ai = w.global::<Ai>();
    ai.set_lines(model(Vec::new()));
    ai.set_confirm("".into());
    ai.set_busy(false);
}

fn send(ctx: &Ctx, question: String) {
    let Some(w) = ctx.ui.upgrade() else { return };
    let ai = w.global::<Ai>();
    let question = question.trim().to_string();
    if question.is_empty() || ai.get_busy() {
        return;
    }
    let (Some(api), Some(key)) = (ctx.api(), key(ctx)) else { return };
    let model_id = agent::MODELS.get(ai.get_model() as usize).unwrap_or(&agent::MODELS[0]).0;
    let effort = agent::EFFORTS.get(ai.get_effort() as usize).unwrap_or(&"medium");
    let user = ctx.st.lock().unwrap().user.as_ref().map(|u| u.display_name.clone()).unwrap_or_default();
    ai.set_input("".into());
    ai.set_busy(true);
    push(&w, true, &question);
    let (mut history, round) = {
        let chat = CHAT.lock().unwrap();
        (chat.history.clone(), chat.round)
    };
    let ui = ctx.ui.clone();
    // a hora vai junto da pergunta (e não no texto fixo, que precisa ficar igual a conversa toda)
    let sent = format!("[agora: {}] {question}", when(chrono::Local::now().timestamp_millis()));
    thread::spawn(move || {
        let confirm = |text: &str| {
            let (tx, rx) = mpsc::channel();
            {
                let mut chat = CHAT.lock().unwrap();
                if chat.round != round {
                    return false;
                }
                chat.waiting = Some(tx);
            }
            let text = text.to_string();
            let _ = ui.upgrade_in_event_loop(move |w| w.global::<Ai>().set_confirm(text.into()));
            rx.recv().unwrap_or(false)
        };
        let reply = agent::ask(
            &mut history,
            &sent,
            model_id,
            effort,
            &user,
            &|body| {
                // conversa descartada: não gasta mais nada da conta
                if CHAT.lock().unwrap().round != round {
                    return Err(String::new());
                }
                agent::post(&key, body)
            },
            &|name, input| agent::run_tool(&api, name, input, when, &confirm),
        );
        let _ = ui.upgrade_in_event_loop(move |w| {
            {
                let mut chat = CHAT.lock().unwrap();
                if chat.round != round {
                    return;
                }
                chat.history = history;
            }
            w.global::<Ai>().set_busy(false);
            match reply {
                Ok(text) => push(&w, false, &text),
                Err(e) => push(&w, false, &format!("⚠ {e}")),
            }
        });
    });
}

fn set_pref(ctx: &Ctx, change: impl FnOnce(&mut Prefs)) {
    let mut p = ctx.prefs.lock().unwrap();
    change(&mut p);
    novinho_client_core::prefs::save_prefs(&p);
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let ai = window.global::<Ai>();
    let c = ctx.clone();
    ai.on_opened(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let ai = w.global::<Ai>();
        ai.set_has_key(key(&c).is_some());
        let p = c.prefs.lock().unwrap();
        ai.set_model(p.ai_model.min(agent::MODELS.len() - 1) as i32);
        ai.set_effort(p.ai_effort.min(agent::EFFORTS.len() - 1) as i32);
    });
    let c = ctx.clone();
    ai.on_save_key(move || {
        let Some(w) = c.ui.upgrade() else { return };
        let ai = w.global::<Ai>();
        let typed = ai.get_key_input().trim().to_string();
        if typed.is_empty() {
            return;
        }
        let Some(enc) = secret::protect(typed.as_bytes()) else {
            c.toast(false, "O Windows não deixou proteger a chave.");
            return;
        };
        set_pref(&c, |p| p.ai_key = secret::to_hex(&enc));
        ai.set_key_input("".into());
        ai.set_has_key(true);
    });
    let c = ctx.clone();
    ai.on_remove_key(move || {
        let Some(w) = c.ui.upgrade() else { return };
        set_pref(&c, |p| p.ai_key.clear());
        reset(&w);
        w.global::<Ai>().set_has_key(false);
    });
    let c = ctx.clone();
    ai.on_pick_model(move |i| {
        let Some(w) = c.ui.upgrade() else { return };
        let ai = w.global::<Ai>();
        if ai.get_model() == i {
            return;
        }
        set_pref(&c, |p| p.ai_model = i.max(0) as usize);
        reset(&w);
        ai.set_model(i);
    });
    let c = ctx.clone();
    ai.on_pick_effort(move |i| {
        let Some(w) = c.ui.upgrade() else { return };
        set_pref(&c, |p| p.ai_effort = i.max(0) as usize);
        w.global::<Ai>().set_effort(i);
    });
    let c = ctx.clone();
    ai.on_send(move |q| send(&c, q.to_string()));
    let weak = window.as_weak();
    ai.on_answer(move |yes| {
        if let Some(tx) = CHAT.lock().unwrap().waiting.take() {
            let _ = tx.send(yes);
        }
        if let Some(w) = weak.upgrade() {
            w.global::<Ai>().set_confirm("".into());
        }
    });
    let weak = window.as_weak();
    ai.on_clear(move || {
        if let Some(w) = weak.upgrade() {
            reset(&w);
        }
    });
}
