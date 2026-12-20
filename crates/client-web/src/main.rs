//! Novinho no navegador (Rust -> WebAssembly, Leptos). Mobile first.
mod admin;
mod api;
mod auth;
mod call;
mod home;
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
    }
    view! {
        <div class="app">
            <Show when=move || c.held.get().is_none() fallback=move || view! { <auth::Recovery c=c /> }>
                <Show when=move || c.token.get().is_some() fallback=move || view! { <Entry c=c /> }>
                    <Main c=c />
                </Show>
            </Show>
            <Show when=move || !c.toast.get().is_empty()><div class="toast">{move || c.toast.get()}</div></Show>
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

/// Telas depois do login.
#[component]
fn Main(c: Ctx) -> impl IntoView {
    view! {
        {move || match c.screen.get() {
            Screen::Home | Screen::Chat => view! { <home::HomeShell c=c /> }.into_any(),
            Screen::Call => view! { <call::CallScreen c=c /> }.into_any(),
            Screen::Profile => view! { <profile::Profile c=c /> }.into_any(),
            Screen::EditProfile => view! { <profile::EditProfile c=c /> }.into_any(),
            Screen::Settings => view! { <profile::Settings c=c /> }.into_any(),
            Screen::Appearance => view! { <profile::Appearance c=c /> }.into_any(),
            Screen::Security | Screen::Devices => view! { <profile::Security c=c /> }.into_any(),
            Screen::Notifications => view! { <profile::Notifications c=c /> }.into_any(),
            Screen::Voice => view! { <profile::VoiceSettings c=c /> }.into_any(),
            Screen::Members => view! { <profile::Members c=c /> }.into_any(),
            Screen::AdminServer => view! { <admin::AdminServer c=c /> }.into_any(),
        }}
        {move || c.card.get().map(|id| view! { <profile::MemberCard c=c id=id /> })}
    }
}

fn main() {
    console_error_panic_hook::set_once();
    mount_to_body(App);
}
