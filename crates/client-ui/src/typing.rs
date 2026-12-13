//! "Fulano está digitando": aviso o servidor enquanto escrevo e mostro quem está escrevendo aqui.
use std::{
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

use novinho_proto::{Id, User};
use slint::{ComponentHandle, Timer, TimerMode};

use crate::{Compose, Ctx, MainWindow};

/// Sem outro aviso neste tempo, a pessoa parou.
const HOLD: Duration = Duration::from_secs(5);
/// De quanto em quanto tempo repito o meu aviso enquanto continuo escrevendo.
const AGAIN: Duration = Duration::from_millis(2500);

struct Writer {
    channel: Id,
    user: Id,
    name: String,
    at: Instant,
}

static WRITERS: Mutex<Vec<Writer>> = Mutex::new(Vec::new());
static SENT: Mutex<Option<(Id, Instant)>> = Mutex::new(None);

/// Alguém está escrevendo no canal (ou na conversa direta).
pub(crate) fn arrived(channel: Id, user: &User) {
    let mut list = WRITERS.lock().unwrap();
    list.retain(|w| !(w.channel == channel && w.user == user.id));
    list.push(Writer { channel, user: user.id, name: user.display_name.clone(), at: Instant::now() });
}

/// A mensagem dela chegou: parou de escrever.
pub(crate) fn stopped(channel: Id, user: Id) {
    WRITERS.lock().unwrap().retain(|w| !(w.channel == channel && w.user == user));
    // se fui eu que mandei, a próxima letra já avisa de novo
    SENT.lock().unwrap().take_if(|s| s.0 == channel);
}

/// O texto do aviso, com quem começou primeiro na frente.
fn label(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [a] => format!("{a} está digitando"),
        [a, b] => format!("{a} e {b} estão digitando"),
        [a, b, c] => format!("{a}, {b} e {c} estão digitando"),
        _ => "Várias pessoas estão digitando".into(),
    }
}

/// Escrevi uma letra: avisa no máximo a cada `AGAIN`.
fn keystroke(c: &Ctx) {
    let channel = c.st.lock().unwrap().cur_channel;
    if channel == 0 {
        return;
    }
    {
        let mut sent = SENT.lock().unwrap();
        if sent.is_some_and(|(ch, at)| ch == channel && at.elapsed() < AGAIN) {
            return;
        }
        *sent = Some((channel, Instant::now()));
    }
    if let Some(api) = c.api() {
        // servidor antigo não conhece o aviso: o erro é ignorado
        thread::spawn(move || {
            let _ = api.typing(channel);
        });
    }
}

pub(crate) fn wire(window: &MainWindow, ctx: &Ctx) {
    let c = ctx.clone();
    window.global::<Compose>().on_keystroke(move || keystroke(&c));
    let t = Box::leak(Box::new(Timer::default()));
    let (c, weak) = (ctx.clone(), window.as_weak());
    t.start(TimerMode::Repeated, Duration::from_millis(250), move || {
        let Some(w) = weak.upgrade() else { return };
        let (channel, me) = {
            let s = c.st.lock().unwrap();
            (s.cur_channel, s.user.as_ref().map(|u| u.id))
        };
        let text = {
            let mut list = WRITERS.lock().unwrap();
            list.retain(|w| w.at.elapsed() < HOLD);
            label(&list.iter().filter(|w| w.channel == channel && Some(w.user) != me).map(|w| w.name.as_str()).collect::<Vec<_>>())
        };
        let g = w.global::<Compose>();
        if g.get_typing_text().as_str() != text {
            g.set_typing_text(text.into());
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frase_de_quem_esta_digitando() {
        assert_eq!(label(&[]), "");
        assert_eq!(label(&["Ana"]), "Ana está digitando");
        assert_eq!(label(&["Ana", "Bia"]), "Ana e Bia estão digitando");
        assert_eq!(label(&["Ana", "Bia", "Cadu"]), "Ana, Bia e Cadu estão digitando");
        assert_eq!(label(&["a", "b", "c", "d"]), "Várias pessoas estão digitando");
    }
}
