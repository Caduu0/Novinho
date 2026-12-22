//! Novinho no navegador (Rust -> WebAssembly, Leptos). Mobile first.
mod admin;
mod api;
mod auth;
mod call;
mod crop;
mod home;
mod icons;
mod look;
mod improve;
mod logtext;
mod profile;
mod rich;
mod state;
mod ui;

use leptos::mount::mount_to_body;
use leptos::prelude::*;
use leptos::task::spawn_local;

use state::*;

#[component]
fn App() -> impl IntoView {
    let c = Ctx::new();
    Effect::new(move |_| look::apply(&c.look.get()));
    // link de convite: abre direto na etapa 2 com o código já aplicado
    if let Some(code) = auth::invite_from_path() {
        c.signup.set(true);
        c.invite_link.set(true);
        c.invite_code.set(code.clone());
        spawn_local(async move { auth::check_code(c, code).await });
    }
    // sessão salva: continua de onde parou
    if let Some(t) = sget("novinho_token") {
        c.token.set(Some(t.clone()));
        start_gateway(c, t);
        // sessão salva que já não vale (banco recriado, saiu em outro aparelho): volta para o login
        spawn_local(async move {
            if let Err(e) = c.api().me().await {
                if e == api::SESSION_GONE {
                    logout(c);
                    c.fail(e);
                }
            }
        });
    }
    view! {
        <div class="app">
            <Show when=move || c.held.get().is_none() fallback=move || view! { <auth::Recovery c=c /> }>
                <Show when=move || c.token.get().is_some() fallback=move || view! { <Entry c=c /> }>
                    <Main c=c />
                </Show>
            </Show>
            <Toasts c=c />
        </div>
    }
}

/// Telas antes do login.
#[component]
fn Entry(c: Ctx) -> impl IntoView {
    view! {
        <Show when=move || c.setup.get().is_none() fallback=move || view! { <auth::SetupMfa c=c /> }>
            <Show when=move || c.ticket.get().is_none() fallback=move || view! { <auth::Verify c=c /> }>
                <Show when=move || c.signup.get() fallback=move || view! { <auth::Login c=c /> }><auth::Signup c=c /></Show>
            </Show>
        </Show>
    }
}

/// Telas de base (o resto abre por cima, na janela de Configurações).
fn base(s: Screen) -> bool {
    matches!(s, Screen::Home | Screen::Chat | Screen::Call | Screen::Members)
}

/// Telas depois do login: a tela principal fica sempre embaixo; o resto abre por cima
/// (no celular ocupa a tela toda; no PC vira uma janela no meio da tela — só CSS).
#[component]
fn Main(c: Ctx) -> impl IntoView {
    // telas de base ficam embaixo das janelas; "prev" é a conversa para onde a call volta
    Effect::new(move |_| {
        let s = c.screen.get();
        if base(s) {
            c.under.set(s);
        }
        if matches!(s, Screen::Home | Screen::Chat) {
            c.prev.set(s);
        }
    });
    // Ctrl+K abre a busca; Esc fecha o que estiver aberto (como no app de PC)
    let keys = window_event_listener(leptos::ev::keydown, move |e| {
        if (e.ctrl_key() || e.meta_key()) && !e.shift_key() && !e.alt_key() && e.key().eq_ignore_ascii_case("k") {
            e.prevent_default();
            c.quick.update(|q| *q = !*q);
            return;
        }
        if e.key() != "Escape" || e.default_prevented() {
            return;
        }
        for s in [c.quick, c.sheet, c.pins_open] {
            if s.get_untracked() {
                return s.set(false);
            }
        }
        if c.leave.get_untracked().is_some() {
            c.leave.set(None)
        } else if c.crop.get_untracked().is_some() {
            // a janela de recorte cuida do próprio Esc
        } else if c.menu.get_untracked().is_some() {
            c.menu.set(None)
        } else if c.card.get_untracked().is_some() {
            c.card.set(None)
        } else if c.screen.get_untracked() == Screen::Call && web_sys::window().and_then(|w| w.document()).is_some_and(|d| d.fullscreen_element().is_some()) {
            // o Esc só sai da tela cheia
        } else if !matches!(c.screen.get_untracked(), Screen::Home | Screen::Chat) {
            close_win(c)
        }
    });
    on_cleanup(move || keys.remove());
    // voltou para a aba: a aparência pode ter mudado no app
    let back = window_event_listener(leptos::ev::Custom::<leptos::ev::Event>::new("focus"), move |_| spawn_local(async move { look::load(c).await }));
    on_cleanup(move || back.remove());
    view! {
        <home::HomeShell c=c />
        <Show when=move || !base(c.screen.get())><profile::SettingsWin c=c /></Show>
        <home::MsgMenu c=c />
        {move || c.card.get().map(|id| view! { <profile::MemberCard c=c id=id /> })}
        {move || c.crop.get().map(|r| view! { <crop::CropWin c=c req=r /> })}
        {move || c.leave.get().map(|go| view! {
            <div class="mshade top9" on:click=move |_| c.leave.set(None)>
                <div class="modal confirm" on:click=|e| e.stop_propagation()>
                    <h3>"Sair sem salvar?"</h3><p>"Você fez alterações que ainda não foram salvas. Se sair agora, elas se perdem."</p>
                    <div class="ufoot"><button class="btn ghost" on:click=move |_| c.leave.set(None)>"Cancelar"</button>
                        <button class="btn red" on:click=move |_| { c.leave.set(None); c.dirty.set(false); go.run(()) }>"Sair sem salvar"</button></div>
                </div>
            </div>
        })}
    }
}

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}

/// Avisos flutuantes: celular no topo, PC no canto de baixo à direita (igual ao app de PC).
#[component]
fn Toasts(c: state::Ctx) -> impl IntoView {
    use state::ToastKind as K;
    view! {
        <div class="ntw" role="status" aria-live="polite">
            <For each=move || c.toasts.get() key=|t| t.id let:t>
                {
                    let id = t.id;
                    let (cls, ic) = match t.kind { K::Ok => ("nt ok", "check"), K::Err => ("nt err", "alert"), K::Info => ("nt info", "info") };
                    view! {
                        <div class=cls>
                            <span class="i"><icons::I n=ic /></span>
                            <span class="t">{t.text.clone()}</span>
                            <button class="x" aria-label="Fechar" on:click=move |_| c.toasts.update(|v| v.retain(|x| x.id != id))><icons::I n="close" /></button>
                            <span class="bar"></span>
                        </div>
                    }
                }
            </For>
        </div>
    }
}
