//! Call de voz em grade (LiveKit pelo navegador).
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::state::*;
use crate::ui::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    async fn join(url: &str, token: &str, with_mic: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    async fn mute(m: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn deaf(d: bool);
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    async fn camera(on: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    async fn screen(on: bool) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn speaking() -> String;
}

/// Tocou num canal de voz: abre a tela da call (entra se ainda não estiver nela).
pub fn enter(c: Ctx, id: Id, name: String) {
    c.cur_title.set(name);
    c.screen.set(Screen::Call);
    if c.voice.get_untracked() == Some(id) {
        return;
    }
    spawn_local(async move {
        if c.voice.get_untracked().is_some() {
            let _ = leave().await;
        }
        let a = c.api();
        match a.voice_token(id).await {
            Ok(v) => match join(&v.url, &v.token, true).await {
                Ok(_) => {
                    let _ = a.voice_state(Some(id)).await;
                    c.mic_off.set(false);
                    c.deaf.set(false);
                    c.cam.set(false);
                    c.scr.set(false);
                    c.voice_since.set(now());
                    c.voice.set(Some(id));
                    poll(c, id);
                }
                Err(e) => {
                    c.fail(format!("Não consegui entrar na call: {}", e.as_string().unwrap_or_default()));
                    c.screen.set(Screen::Home);
                }
            },
            Err(e) => {
                c.fail(e);
                c.screen.set(Screen::Home);
            }
        }
    });
}

/// De 400 em 400 ms: quem está falando (borda verde) e o relógio.
fn poll(c: Ctx, id: Id) {
    spawn_local(async move {
        while c.voice.get_untracked() == Some(id) {
            let s = speaking();
            c.speaking.set(s.split(',').filter(|x| !x.is_empty()).map(String::from).collect());
            TimeoutFuture::new(400).await;
        }
        c.speaking.set(Default::default());
    });
}

pub fn hangup(c: Ctx) {
    spawn_local(async move {
        let _ = leave().await;
        let _ = c.api().voice_state(None).await;
        c.voice.set(None);
        c.screen.set(Screen::Home);
    });
}

#[component]
pub fn CallScreen(c: Ctx) -> impl IntoView {
    let ticks = RwSignal::new(0u32);
    spawn_local(async move {
        loop {
            TimeoutFuture::new(1000).await;
            if c.screen.get_untracked() != Screen::Call {
                break;
            }
            ticks.update(|t| *t += 1);
        }
    });
    let clock = move || {
        ticks.get();
        let s = ((now() - c.voice_since.get()) / 1000.0).max(0.0) as u64;
        format!("{:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
    };
    let people = move || {
        let Some(id) = c.voice.get().or_else(|| c.cur.get().map(|x| x.id)) else { return vec![] };
        c.vstates.get().into_iter().filter(|s| s.channel_id == id).collect::<Vec<_>>()
    };
    view! {
        <div class="screen call">
            <div class="top" style="background:none;border:0">
                <button class="ib" on:click=move |_| c.screen.set(Screen::Home) aria-label="Minimizar">"⌄"</button>
                <h2>"🔊 "{move || c.cur_title.get()}<small style="color:var(--ok)">{move || if c.voice.get().is_some() { format!("● conectado · {}", clock()) } else { "conectando…".to_string() }}</small></h2>
            </div>
            <div class="grid">
                <For each=people key=|s| (s.user.id, s.status.self_mute) children=move |s| {
                    let id = s.user.id;
                    let sid = id.to_string();
                    let sid2 = sid.clone();
                    let name = s.user.display_name.clone();
                    view! {
                        <div class="tile" class:talk=move || c.speaking.get().contains(&sid)>
                            <div class="vid" id=format!("vid-{sid2}")></div>
                            <Av c=c id=id name=name.clone() size=72 />
                            <span class="nm">{name}{if s.status.self_mute { " 🔇" } else { "" }}</span>
                        </div>
                    }
                } />
            </div>
            <div class="ctrl">
                <button class:off=move || c.mic_off.get() on:click=move |_| { let v = !c.mic_off.get_untracked(); c.mic_off.set(v); spawn_local(async move { let _ = mute(v).await; }); } aria-label="Microfone">{move || if c.mic_off.get() { "🔇" } else { "🎤" }}</button>
                <button class:off=move || c.deaf.get() on:click=move |_| { let v = !c.deaf.get_untracked(); c.deaf.set(v); deaf(v); } aria-label="Fone">{move || if c.deaf.get() { "🔕" } else { "🎧" }}</button>
                <button class:on=move || c.cam.get() on:click=move |_| { let v = !c.cam.get_untracked(); c.cam.set(v); spawn_local(async move { if camera(v).await.is_err() { c.cam.set(false); c.fail("Não consegui abrir a câmera.") } }); } aria-label="Câmera">"📷"</button>
                <button class:on=move || c.scr.get() on:click=move |_| { let v = !c.scr.get_untracked(); c.scr.set(v); spawn_local(async move { if screen(v).await.is_err() { c.scr.set(false); c.fail("Este aparelho não consegue transmitir a tela.") } }); } aria-label="Transmitir tela">"🖥️"</button>
                <button class="end" on:click=move |_| hangup(c) aria-label="Sair da call">"📞"</button>
            </div>
        </div>
    }
}
