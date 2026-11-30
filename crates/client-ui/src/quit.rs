//! Fechar o app. Fechar de verdade (X, Alt+F4, Windows desligando, reiniciar para atualizar) sai da
//! call antes de encerrar. Minimizar NÃO é fechar: a pessoa continua na call. Não há modo "bandeja".

use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Mutex, OnceLock,
    },
    thread,
    time::Duration,
};

use slint::{CloseRequestResponse, ComponentHandle};

use crate::{overlay, win, Ctx, MainWindow};

/// Tempo máximo para deixar a call antes de fechar assim mesmo.
const LIMIT: Duration = Duration::from_secs(4);
/// Com o Windows desligando há menos tempo.
pub const LIMIT_ON_SHUTDOWN: Duration = Duration::from_secs(2);

static CLOSING: AtomicBool = AtomicBool::new(false);
static CTX: OnceLock<Ctx> = OnceLock::new();
/// A saída da call em andamento (o programa só termina depois dela).
static LEAVING: Mutex<Option<thread::JoinHandle<()>>> = Mutex::new(None);

/// Chamar no fim do programa.
pub fn wait_leaving() {
    let leaving = LEAVING.lock().unwrap().take();
    if let Some(t) = leaving {
        let _ = t.join();
    }
}

/// O app já está fechando (o overlay não volta a aparecer).
pub fn closing() -> bool {
    CLOSING.load(Ordering::SeqCst)
}

/// Sai da call (se estiver em uma): deixa a sala de voz e avisa o servidor, como o botão de sair.
/// Volta quando terminar ou quando o prazo acabar.
pub fn leave_call_now(limit: Duration) {
    let Some(ctx) = CTX.get() else { return };
    leave(ctx, limit);
}

fn leave(ctx: &Ctx, limit: Duration) {
    let voice = ctx.voice.lock().unwrap().clone();
    // só avisa o servidor se a call é DESTE aparelho: a mesma conta pode estar em call em outro
    // já zera aqui: o "ainda estou na call" que o app repete a cada poucos segundos não pode desfazer a saída
    let in_call = std::mem::take(&mut ctx.st.lock().unwrap().voice_channel) != 0;
    let told = match ctx.api().filter(|_| in_call) {
        Some(api) => {
            let (done, wait) = mpsc::channel();
            thread::spawn(move || {
                let _ = api.set_voice_state(None);
                let _ = done.send(());
            });
            Some(wait)
        }
        None => None,
    };
    let start = std::time::Instant::now();
    if let Some(voice) = voice {
        voice.leave_and_wait(limit);
    }
    if let Some(told) = told {
        let _ = told.recv_timeout(limit.saturating_sub(start.elapsed()).max(Duration::from_millis(300)));
    }
}

/// A pessoa fechou o app: some da tela na hora, sai da call e encerra o programa.
fn close(window: &MainWindow) {
    if CLOSING.swap(true, Ordering::SeqCst) {
        return;
    }
    let _ = window.hide();
    // o overlay é outra janela: aberto, ele sozinho mantinha o programa rodando
    if let Some(o) = overlay::handle().and_then(|o| o.upgrade()) {
        let _ = o.hide();
    }
    // garantia: nenhum Novinho escondido fica para trás, mesmo que algo trave na saída
    thread::spawn(|| {
        thread::sleep(LIMIT + Duration::from_secs(4));
        std::process::exit(0);
    });
    let leaving = thread::spawn(|| {
        leave_call_now(LIMIT);
        let _ = slint::invoke_from_event_loop(|| {
            let _ = slint::quit_event_loop();
        });
    });
    *LEAVING.lock().unwrap() = Some(leaving);
}

pub(crate) fn wire(window: &MainWindow, ctx: &Ctx) {
    let _ = CTX.set(ctx.clone());
    // o X da barra de título
    let w = window.as_weak();
    window.on_close_window(move || {
        if let Some(w) = w.upgrade() {
            close(&w);
        }
    });
    // Alt+F4 e "Fechar janela" da barra de tarefas
    let w = window.as_weak();
    window.window().on_close_requested(move || {
        if let Some(w) = w.upgrade() {
            close(&w);
        }
        CloseRequestResponse::KeepWindowShown
    });
    // Windows desligando, reiniciando ou saindo da conta
    win::on_session_end(|| {
        CLOSING.store(true, Ordering::SeqCst);
        leave_call_now(LIMIT_ON_SHUTDOWN);
    });
}
