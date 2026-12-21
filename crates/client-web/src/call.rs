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
    c.vname.set(name);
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
            Ok(v) => match join(&v.url, &v.token, !c.mic_off.get_untracked()).await {
                Ok(_) => {
                    let _ = a.voice_state(Some(id)).await;
                    c.cam.set(false);
                    c.scr.set(false);
                    c.voice_since.set(now());
                    c.voice.set(Some(id));
                    if c.deaf.get_untracked() {
                        deaf(true);
                    }
                    send_status(c);
                    poll(c, id);
                    heartbeat(c, id);
                }
                Err(e) => {
                    c.fail(format!("Não consegui entrar na call: {}", e.as_string().unwrap_or_default()));
                    close_win(c);
                }
            },
            Err(e) => {
                c.fail(e);
                close_win(c);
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

/// Tocou "mover" de um moderador: troca de canal sem abrir a tela da call.
pub fn move_to(c: Ctx, id: Id, name: String) {
    let screen = c.screen.get_untracked();
    enter(c, id, name);
    if screen != Screen::Call {
        c.screen.set(screen);
    }
}

/// Reafirma ao servidor onde estou na call (depois de reconectar).
pub fn resend_status(c: Ctx) {
    send_status(c);
}

/// A cada 8 s, como no app de PC: repete em que call estou e confere quem está em cada canal
/// (a lista nunca fica errada se um aviso se perder) e o mudo imposto por moderador.
fn heartbeat(c: Ctx, id: Id) {
    spawn_local(async move {
        loop {
            TimeoutFuture::new(8000).await;
            if c.voice.get_untracked() != Some(id) {
                return;
            }
            send_status(c);
            let Some(g) = c.guild.get_untracked() else { continue };
            if let Ok(vs) = c.api().voice_states(g.id).await {
                c.vstates.set(vs.clone());
                let me = c.user.get_untracked().map(|u| u.id);
                if let Some(v) = vs.iter().find(|v| v.channel_id == id && Some(v.user.id) == me) {
                    if (v.forced_mic, v.forced_deaf) != c.forced.get_untracked() {
                        apply_forced(c, v.forced_mic, v.forced_deaf);
                    }
                }
            }
        }
    });
}

/// Um moderador mutou ou liberou meu microfone / fone (igual ao app de PC).
pub fn apply_forced(c: Ctx, mic: bool, deafen: bool) {
    let (was_mic, was_deaf) = c.forced.get_untracked();
    c.forced.set((mic, deafen));
    if deafen {
        set_voice_raw(c, true, true);
    } else if mic {
        set_voice_raw(c, true, c.deaf.get_untracked());
    }
    // liberou: devolve o que o moderador tinha tirado
    if was_deaf && !deafen {
        set_voice_raw(c, c.mic_off.get_untracked(), false);
    }
    if (was_mic || was_deaf) && !mic && !deafen {
        set_voice_raw(c, false, c.deaf.get_untracked());
    }
    c.vstates.update(|v| if let Some(me) = c.user.get_untracked() { if let Some(x) = v.iter_mut().find(|x| x.user.id == me.id) { x.forced_mic = mic; x.forced_deaf = deafen } });
    if mic || deafen {
        c.info(if deafen { "Um moderador mutou o seu fone." } else { "Um moderador mutou o seu microfone." });
    }
}

/// Conta para o servidor como estou (mudo, sem som, transmitindo) para os outros verem os ícones.
fn send_status(c: Ctx) {
    let Some(id) = c.voice.get_untracked() else { return };
    let st = VoiceStatus { self_mute: c.mic_off.get_untracked(), self_deaf: c.deaf.get_untracked(), sharing: c.scr.get_untracked(), platform: platform(), ..Default::default() };
    spawn_local(async move {
        let _ = c.api().voice_status(id, st).await;
    });
}

/// Liga/desliga o microfone (vale também fora da call: já entra mudo).
/// Mic: igual ao app de PC. Mutar sozinho não mexe no fone; desmutar com o fone mutado desfaz os dois.
pub fn toggle_mic(c: Ctx) {
    if c.deaf.get_untracked() {
        set_voice(c, false, false);
    } else {
        set_voice(c, !c.mic_off.get_untracked(), false);
    }
}

/// Fone: igual ao app de PC. Mutar o fone muta o mic junto; desmutar o fone desmuta os dois.
pub fn toggle_deaf(c: Ctx) {
    let d = !c.deaf.get_untracked();
    set_voice(c, d, d);
}

fn set_voice(c: Ctx, mic_off: bool, deafened: bool) {
    // mudo de moderador: não dá para desmutar até ele liberar
    let (fm, fd) = c.forced.get_untracked();
    if (fd && !deafened) || ((fm || fd) && !mic_off) {
        c.info("Um moderador mutou você nesta call. Só ele pode liberar.");
        return;
    }
    set_voice_raw(c, mic_off, deafened);
}

fn set_voice_raw(c: Ctx, mic_off: bool, deafened: bool) {
    let (m0, d0) = (c.mic_off.get_untracked(), c.deaf.get_untracked());
    c.mic_off.set(mic_off);
    c.deaf.set(deafened);
    if c.voice.get_untracked().is_some() {
        if m0 != mic_off {
            spawn_local(async move {
                let _ = mute(mic_off).await;
            });
        }
        if d0 != deafened {
            deaf(deafened);
        }
        send_status(c);
    }
}

pub fn toggle_cam(c: Ctx) {
    let v = !c.cam.get_untracked();
    c.cam.set(v);
    spawn_local(async move {
        if camera(v).await.is_err() {
            c.cam.set(false);
            c.fail("Não consegui abrir a câmera.")
        }
    });
}

pub fn toggle_screen(c: Ctx) {
    let v = !c.scr.get_untracked();
    c.scr.set(v);
    spawn_local(async move {
        if screen(v).await.is_err() {
            c.scr.set(false);
            c.fail("Este aparelho não consegue transmitir a tela.")
        } else {
            send_status(c);
        }
    });
}

pub fn hangup(c: Ctx) {
    spawn_local(async move {
        let _ = leave().await;
        let _ = c.api().voice_state(None).await;
        c.voice.set(None);
        c.forced.set((false, false));
        c.cam.set(false);
        c.scr.set(false);
        if c.screen.get_untracked() == Screen::Call {
            close_win(c);
        }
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
            <div class="top">
                <button class="ib" on:click=move |_| close_win(c) aria-label="Minimizar"><I n="shrink" /></button>
                <I n="volume" class="mute" />
                <h2>{move || c.vname.get()}<small class="ok">{move || if c.voice.get().is_some() { format!("Voz conectada · {}", clock()) } else { "Conectando…".to_string() }}</small></h2>
            </div>
            <div class="grid">
                <For each=people key=|s| (s.user.id, s.status.self_mute, s.status.self_deaf, s.status.sharing, s.forced_mic, s.forced_deaf, s.status.platform.clone()) children=move |s| {
                    let id = s.user.id;
                    let sid = id.to_string();
                    let sid2 = sid.clone();
                    let name = s.user.display_name.clone();
                    view! {
                        <div class="tile" class:talk=move || c.speaking.get().contains(&sid)>
                            <div class="vid" id=format!("vid-{sid2}")></div>
                            <Av c=c id=id name=name.clone() size=72 />
                            <span class="nm">{name}
                                {crate::ui::plat_icon(&s.status.platform, "sm")}
                                {(s.status.self_mute || s.forced_mic).then(|| view! { <I n="mic-off" class=if s.forced_mic { "sm red" } else { "sm" } /> })}
                                {(s.status.self_deaf || s.forced_deaf).then(|| view! { <I n="headphones-off" class=if s.forced_deaf { "sm red" } else { "sm" } /> })}
                                {s.status.sharing.then(|| view! { <b class="live">"AO VIVO"</b> })}
                            </span>
                        </div>
                    }
                } />
            </div>
            <div class="ctrl">
                <button class:off=move || c.mic_off.get() on:click=move |_| toggle_mic(c) aria-label="Microfone">{move || view! { <I n=if c.mic_off.get() { "mic-off" } else { "mic" } /> }}</button>
                <button class:off=move || c.deaf.get() on:click=move |_| toggle_deaf(c) aria-label="Fone">{move || view! { <I n=if c.deaf.get() { "headphones-off" } else { "headphones" } /> }}</button>
                <button class:on=move || c.cam.get() on:click=move |_| toggle_cam(c) aria-label="Câmera"><I n="camera" /></button>
                <button class:on=move || c.scr.get() on:click=move |_| toggle_screen(c) aria-label="Transmitir tela"><I n="screen" /></button>
                <button class="end" on:click=move |_| hangup(c) aria-label="Sair da call"><I n="hangup" /></button>
            </div>
        </div>
    }
}

/// De onde esta pessoa está na call: celular ou computador (pelo navegador).
pub fn platform() -> String {
    let Some(w) = web_sys::window() else { return "web".into() };
    let ua = w.navigator().user_agent().unwrap_or_default();
    let coarse = w.match_media("(pointer: coarse)").ok().flatten().is_some_and(|m| m.matches());
    let mobile_ua = ["Mobi", "Android", "iPhone", "iPad", "iPod"].iter().any(|k| ua.contains(k));
    if mobile_ua || (coarse && ua.contains("Macintosh")) {
        "mobile".into()
    } else if ua.is_empty() {
        "web".into()
    } else if coarse {
        // tela de toque sem cara de celular (tablet com Windows, por exemplo): não dá para ter certeza
        "web".into()
    } else {
        "pc".into()
    }
}
