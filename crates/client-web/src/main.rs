//! Novinho no navegador (Rust -> WebAssembly, Leptos). Mobile first.
mod admin;
mod api;
mod auth;
mod call;
mod crop;
mod home;
mod icons;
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
    c.apply_theme();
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

/// Telas depois do login: a tela principal fica sempre embaixo; o resto abre por cima
/// (no celular ocupa a tela toda; no PC vira uma janela no meio da tela — só CSS).
#[component]
fn Main(c: Ctx) -> impl IntoView {
    Effect::new(move |_| {
        let s = c.screen.get();
        if matches!(s, Screen::Home | Screen::Chat) {
            c.under.set(s);
        }
    });
    // Esc fecha a janela/menu aberto (como no app de PC)
    let esc = window_event_listener(leptos::ev::keydown, move |e| {
        if e.key() == "Escape" {
            if c.menu.get_untracked().is_some() {
                c.menu.set(None)
            } else if c.card.get_untracked().is_some() {
                c.card.set(None)
            } else if c.sheet.get_untracked() {
                c.sheet.set(false)
            } else if !matches!(c.screen.get_untracked(), Screen::Home | Screen::Chat) {
                close_win(c)
            }
        }
    });
    on_cleanup(move || esc.remove());
    let kind = move || match c.screen.get() {
        Screen::Home | Screen::Chat => "",
        Screen::Call | Screen::AdminServer => "xl",
        Screen::Profile => "sm",
        Screen::Members => "md",
        _ => "lg",
    };
    view! {
        <home::HomeShell c=c />
        <Show when=move || !kind().is_empty()>
            <div class="win-shade" on:click=move |_| close_win(c)>
                <div class=move || format!("win {}", kind()) on:click=|e| e.stop_propagation()>
                    {move || match c.screen.get() {
                        Screen::Call => view! { <call::CallScreen c=c /> }.into_any(),
                        Screen::Profile => view! { <profile::Profile c=c /> }.into_any(),
                        Screen::Members => view! { <profile::Members c=c /> }.into_any(),
                        Screen::AdminServer => view! { <admin::AdminServer c=c /> }.into_any(),
                        Screen::Settings | Screen::Appearance | Screen::Security | Screen::Devices | Screen::Notifications | Screen::Voice | Screen::EditProfile => view! { <profile::SettingsWin c=c /> }.into_any(),
                        _ => ().into_any(),
                    }}
                </div>
            </div>
        </Show>
        {move || c.card.get().map(|id| view! { <profile::MemberCard c=c id=id /> })}
        {move || c.crop.get().map(|r| view! { <crop::CropWin c=c req=r /> })}
        {move || c.leave.get().map(|go| view! {
            <div class="mshade in top9" on:click=move |_| c.leave.set(None)>
                <div class="modal confirm" on:click=|e| e.stop_propagation()>
                    <h3>"Sair sem salvar?"</h3><p>"Você fez alterações que ainda não foram salvas. Se sair agora, elas se perdem."</p>
                    <div class="ufoot"><button class="btn alt" on:click=move |_| c.leave.set(None)>"Cancelar"</button>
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
