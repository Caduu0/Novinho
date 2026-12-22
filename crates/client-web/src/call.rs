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
    #[wasm_bindgen(js_namespace = NovinhoVoice, js_name = canShare)]
    pub fn can_share() -> bool;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn sharing() -> bool;
    #[wasm_bindgen(js_namespace = NovinhoVoice, js_name = watch)]
    fn js_watch(id: &str);
    #[wasm_bindgen(js_namespace = NovinhoVoice, js_name = unwatch)]
    fn js_unwatch();
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn watching() -> String;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn quiet(q: bool);
    #[wasm_bindgen(js_namespace = NovinhoVoice, catch)]
    async fn full() -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn resume();
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn speaking() -> String;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn state(mute: bool, deaf: bool);
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn hush(ids: &str);
    #[wasm_bindgen(js_namespace = NovinhoVoice, js_name = micCut)]
    fn mic_cut() -> bool;
    #[wasm_bindgen(js_namespace = NovinhoVoice)]
    fn visible() -> bool;
}

#[wasm_bindgen]
extern "C" {
    /// Põe a call inteira em tela cheia (ou tira).
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = fullCall)]
    async fn full_call();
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
        // quem silenciei só para mim no app de PC também fica mudo aqui
        let (token, _) = futures_util::future::join(a.voice_token(id), crate::look::load(c)).await;
        c.hushed.set(c.look_raw.with_untracked(local_mutes));
        apply_hush(c, id);
        if let Ok(v) = &token {
            // voltei com o mudo de moderador ainda valendo: já entro mudo
            if c.voice.get_untracked().is_none() && (v.forced_mic || v.forced_deaf) {
                apply_forced(c, v.forced_mic, v.forced_deaf);
            }
        }
        match token {
            Ok(v) => match join(&v.url, &v.token, !c.mic_off.get_untracked()).await {
                Ok(mic) => {
                    if mic.as_bool() == Some(false) {
                        no_mic(c);
                    }
                    let _ = a.voice_state(Some(id)).await;
                    c.cam.set(false);
                    c.scr.set(false);
                    c.watch.set(None);
                    c.voice_since.set(now());
                    c.voice.set(Some(id));
                    deaf(c.deaf.get_untracked());
                    send_status(c);
                    poll(c, id);
                    heartbeat(c, id);
                    // algum mudo "só para mim": confere na hora se ainda vale
                    if let (false, Some(g)) = (c.hushed.with_untracked(|h| h.0.is_empty()), c.guild.get_untracked()) {
                        if let Ok(vs) = a.voice_states(g.id).await {
                            fresh_states(c, vs);
                        }
                    }
                }
                Err(e) => {
                    c.fail(format!("Não consegui entrar na call: {}", e.as_string().unwrap_or_default()));
                    if c.voice.get_untracked().is_none() {
                        forget_forced(c);
                    }
                    leave_call_screen(c);
                }
            },
            Err(e) => {
                c.fail(e);
                leave_call_screen(c);
            }
        }
    });
}

/// De 400 em 400 ms: quem está falando (borda verde), o relógio e a transmissão (que também pode
/// acabar por fora: "Parar de compartilhar" do navegador, ou quem eu assistia saiu).
fn poll(c: Ctx, id: Id) {
    spawn_local(async move {
        let mut away = false;
        while c.voice.get_untracked() == Some(id) {
            sync_mic(c, &mut away);
            let s = speaking();
            apply_hush(c, id);
            // quem o moderador mutou não é ouvido: também não aparece "falando"
            let cut = c.vstates.with_untracked(|v| silenced_in(v, id));
            c.speaking.set(s.split(',').filter(|x| !x.is_empty() && !cut.iter().any(|m| m == x)).map(String::from).collect());
            sync_share(c);
            TimeoutFuture::new(400).await;
        }
        c.speaking.set(Default::default());
        c.mic_cut.set(false);
        if c.voice.get_untracked().is_none() {
            c.cam.set(false);
            c.scr.set(false);
            c.watch.set(None);
        }
    });
}

/// O aparelho cortou ou devolveu o microfone: os outros veem o ícone de mudo enquanto durar, e quem
/// voltou para o Novinho fica sabendo que não foi ouvido. `away` = o corte pegou a página escondida.
fn sync_mic(c: Ctx, away: &mut bool) {
    let cut = mic_cut();
    *away |= cut && !visible();
    if cut != c.mic_cut.get_untracked() {
        c.mic_cut.set(cut);
        send_status(c);
    }
    if *away && !cut && visible() {
        *away = false;
        c.info("Seu microfone ficou pausado enquanto você estava fora do Novinho. Já voltou.");
    }
}

/// Copia da parte de vídeo o que estou transmitindo e assistindo; se mudou, avisa o servidor.
fn sync_share(c: Ctx) {
    let (on, w) = (sharing(), watching().parse::<Id>().ok());
    let (was_on, was_w) = (c.scr.get_untracked(), c.watch.get_untracked());
    if on != was_on {
        c.scr.set(on);
    }
    if w != was_w {
        c.watch.set(w);
    }
    if on != was_on || w != was_w {
        send_status(c);
    }
}

/// Começa a assistir à transmissão de alguém (ou a ver a minha).
fn watch(c: Ctx, id: Id) {
    js_watch(&id.to_string());
    sync_share(c);
}

fn unwatch(c: Ctx) {
    js_unwatch();
    sync_share(c);
}

/// Nome de exibição de quem está na call.
fn name_in_call(c: Ctx, id: Id) -> String {
    c.vstates.with_untracked(|v| v.iter().find(|s| s.user.id == id).map(|s| s.user.display_name.clone())).unwrap_or_default()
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
                fresh_states(c, vs.clone());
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

/// Quem um moderador mutou na call `channel` (como no app de PC, cada um silencia do seu lado: vale
/// mesmo que o aparelho da pessoa não obedeça).
fn silenced_in(states: &[VoiceState], channel: Id) -> Vec<String> {
    states.iter().filter(|v| v.channel_id == channel && (v.forced_mic || v.forced_deaf)).map(|v| v.user.id.to_string()).collect()
}

/// Quem silenciei "só para mim", lido das configurações da conta que o app de PC guarda.
fn local_mutes(look: &serde_json::Map<String, serde_json::Value>) -> (Vec<String>, MuteMarks) {
    let get = |k: &str| look.get("app").and_then(|a| a.get(k)).cloned().unwrap_or_default();
    (serde_json::from_value(get("muted_peers")).unwrap_or_default(), serde_json::from_value(get("muted_marks")).unwrap_or_default())
}

fn apply_hush(c: Ctx, channel: Id) {
    let mut ids = c.vstates.with_untracked(|v| silenced_in(v, channel));
    ids.extend(c.hushed.with_untracked(|h| h.0.clone()));
    hush(&ids.join(","));
}

/// Quem está em cada call, recém-chegado do servidor. Aproveita e solta os mudos "só para mim" que
/// passaram de 5 minutos fora da call.
pub fn fresh_states(c: Ctx, vs: Vec<VoiceState>) {
    if let Some(me) = c.user.get_untracked().map(|u| u.id) {
        c.hushed.update(|(muted, marks)| {
            let gone = drop_old_mutes(muted.iter(), marks, &vs, me);
            muted.retain(|id| !gone.contains(id));
        });
    }
    c.vstates.set(vs);
}

/// Saí da call: os botões voltam a ser meus, como estavam antes do moderador. Quem diz se o mudo dele
/// continua valendo na volta é o servidor (na chave da call).
pub fn forget_forced(c: Ctx) {
    if c.forced.get_untracked() != (false, false) {
        c.forced.set((false, false));
        let (mic_off, deafened) = c.own_mute.get_untracked();
        set_voice_raw(c, mic_off, deafened);
    }
}

/// Um moderador mutou ou liberou meu microfone / fone (igual ao app de PC).
pub fn apply_forced(c: Ctx, mic: bool, deafen: bool) {
    let (was_mic, was_deaf) = c.forced.get_untracked();
    if !was_mic && !was_deaf && (mic || deafen) {
        c.own_mute.set((c.mic_off.get_untracked(), c.deaf.get_untracked()));
    }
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
    let watching = c.watch.get_untracked().map(|w| name_in_call(c, w)).unwrap_or_default();
    let st = VoiceStatus { self_mute: c.mic_off.get_untracked() || c.mic_cut.get_untracked(), self_deaf: c.deaf.get_untracked(), sharing: c.scr.get_untracked(), watching, platform: platform(), ..Default::default() };
    state(st.self_mute, st.self_deaf);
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

/// O navegador não entregou o microfone: fica mudo de verdade (na tela e para os outros) e avisa.
fn no_mic(c: Ctx) {
    c.mic_off.set(true);
    c.info("Seu microfone não está liberado para o Novinho, então os outros não ouvem você. Libere o microfone nas permissões do navegador e toque nele de novo.");
}

fn set_voice_raw(c: Ctx, mic_off: bool, deafened: bool) {
    let (m0, d0) = (c.mic_off.get_untracked(), c.deaf.get_untracked());
    c.mic_off.set(mic_off);
    c.deaf.set(deafened);
    if c.voice.get_untracked().is_some() {
        if m0 != mic_off {
            spawn_local(async move {
                if mute(mic_off).await.is_err() && !mic_off && c.voice.get_untracked().is_some() {
                    no_mic(c);
                    send_status(c);
                }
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
    let on = !c.scr.get_untracked();
    spawn_local(async move {
        match screen(on).await.map(|v| v.as_string().unwrap_or_default()) {
            Ok(e) if e.is_empty() || e == "cancel" => {}
            Ok(e) => c.fail(format!("Não consegui transmitir a tela: {e}")),
            Err(_) => c.fail("Não consegui transmitir a tela."),
        }
        if c.voice.get_untracked().is_some() {
            sync_share(c);
        }
    });
}

pub fn hangup(c: Ctx) {
    spawn_local(async move {
        let _ = leave().await;
        let _ = c.api().voice_state(None).await;
        c.voice.set(None);
        forget_forced(c);
        c.cam.set(false);
        c.scr.set(false);
        c.watch.set(None);
        leave_call_screen(c);
    });
}

/// A call aberta: no PC ocupa o meio (canais e membros continuam ao lado); no celular, a tela toda.
#[component]
pub fn CallScreen(c: Ctx) -> impl IntoView {
    let ticks = RwSignal::new(0u32);
    spawn_local(async move {
        // para sozinho quando a tela da call sai
        while ticks.try_update(|t| *t += 1).is_some() {
            TimeoutFuture::new(1000).await;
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
    let state = move || {
        if c.voice.get().is_none() {
            return view! { <b class="wait">"Conectando…"</b> }.into_any();
        }
        view! { <b>"Conectado"</b>{move || { let n = people().len(); format!(" {n} {} · {}", if n == 1 { "pessoa" } else { "pessoas" }, clock()) }} }.into_any()
    };
    let me = c.user.get_untracked().map(|u| u.id);
    let big = move |_| spawn_local(async move { full_call().await });
    view! {
        <main class="call" id="call" class:watching=move || c.watch.get().is_some() style=move || format!("--n:{}", people().len())>
            <header class="callh">
                <button class="ib back" on:click=move |_| close_win(c) aria-label="Minimizar a call"><I n="angle-small-down" /></button>
                <span class="green"><I n="volume" /></span>
                <h2>{move || c.vname.get()}<small>{state}</small></h2>
                <span class="pc"><i class="dot"></i>{state}</span>
                <span class="sp"></span>
                <button class="ib box" on:click=big aria-label="Tela cheia" title="Tela cheia"><I n="expand" class="sm" /></button>
            </header>
            {move || c.watch.get().map(|id| view! { <Stage c=c id=id /> })}
            <div class="grid">
                <For each=people key=|s| (s.user.id, s.status.self_mute, s.status.self_deaf, s.status.sharing, !s.status.watching.is_empty(), s.forced_mic, s.forced_deaf, s.status.platform.clone()) children=move |s| {
                    let id = s.user.id;
                    let sid = id.to_string();
                    let sid2 = sid.clone();
                    let name = s.user.display_name.clone();
                    let name2 = name.clone();
                    let sharing = s.status.sharing;
                    view! {
                        <div class="tile" class:tk=move || c.speaking.get().contains(&sid) class:wtt=move || sharing && c.watch.get() != Some(id) style=move || format!("--t:{}", color_of(c, id))>
                            <div class="vid" id=format!("vid-{sid2}")></div>
                            <Av c=c id=id name=name.clone() size=84 />
                            <span class="cm"><I n="camera-fill" class="sm" /></span>
                            <span class="nm"><span class="nmt" style=move || format!("color:{}", member_name_color(c, id))><CName c=c id=id name=name.clone() /></span>
                                {crate::ui::plat_icon(&s.status.platform, "xs")}
                                {(s.status.self_mute || s.forced_mic).then(|| view! { <I n="mic-off" class="xs redt" /> })}
                                {(s.status.self_deaf || s.forced_deaf).then(|| view! { <I n="headphones-off" class="xs redt" /> })}
                                {(!s.status.watching.is_empty()).then(|| view! { <I n="eye" class="xs" /> })}
                            </span>
                            // quem está transmitindo: o quadro inteiro convida a assistir (igual ao app de PC)
                            {sharing.then(|| view! {
                                <Show when=move || c.watch.get() != Some(id) fallback=|| view! { <span class="live">"AO VIVO"</span> }>
                                    <button class="wt" on:click=move |_| watch(c, id)><Av c=c id=id name=name2.clone() size=68 /><span class="live">"AO VIVO"</span>{if me == Some(id) { "Ver a minha tela" } else { "Assistir" }}</button>
                                </Show>
                            })}
                        </div>
                    }
                } />
            </div>
            <div class="bar">
                <button class:off=move || c.mic_off.get() on:click=move |_| toggle_mic(c) aria-label="Microfone" title="Microfone">{move || view! { <I n=if c.mic_off.get() { "mic-off" } else { "mic" } /> }}</button>
                <button class:off=move || c.deaf.get() on:click=move |_| toggle_deaf(c) aria-label="Fone" title="Fone">{move || view! { <I n=if c.deaf.get() { "headphones-off" } else { "headphones" } /> }}</button>
                <button class:on=move || c.cam.get() on:click=move |_| toggle_cam(c) aria-label="Câmera" title="Câmera"><IOn n="camera" on=c.cam /></button>
                {can_share().then(|| view! { <button class:on=move || c.scr.get() on:click=move |_| toggle_screen(c) aria-label="Transmitir tela" title="Transmitir tela"><IOn n="screen" on=c.scr /></button> })}
                <u></u>
                <button class="end" on:click=move |_| hangup(c) aria-label="Sair da call" title="Sair da call"><I n="hangup" /></button>
            </div>
            {(!can_share()).then(|| view! { <p class="noshare">"Este navegador não deixa transmitir a tela, só assistir."</p> })}
        </main>
    }
}

/// A transmissão que estou assistindo, grande, em cima dos quadrinhos (igual ao app de PC).
#[component]
fn Stage(c: Ctx, id: Id) -> impl IntoView {
    let muted = RwSignal::new(false);
    let mine = c.user.get_untracked().is_some_and(|u| u.id == id);
    let name = Memo::new(move |_| c.vstates.with(|v| v.iter().find(|s| s.user.id == id).map(|s| s.user.display_name.clone())).unwrap_or_default());
    // quem mais está com esta mesma transmissão aberta (eu incluso)
    let viewers = Memo::new(move |_| {
        let (n, ch) = (name.get(), c.voice.get());
        c.vstates.with(|v| v.iter().filter(|s| !n.is_empty() && Some(s.channel_id) == ch && s.status.watching == n).map(|s| s.user.display_name.clone()).collect::<Vec<_>>())
    });
    let go_full = move || spawn_local(async move { let _ = full().await; });
    view! {
        <div class="stage" id="stage" on:dblclick=move |_| go_full()>
            <span class="load">"Carregando transmissão…"</span>
            <div class="svid" id="stage-vid" on:click=move |_| resume()></div>
            <div class="shead" on:dblclick=|e| e.stop_propagation()>
                {move || view! { <Av c=c id=id name=name.get() size=34 /> }}
                <span class="t">{if mine { view! { "Minha tela" }.into_any() } else { view! { <i>"Transmissão de "</i>{move || name.get()} }.into_any() }}<small>"Clique duas vezes para tela cheia"</small></span>
                <span class="live">"AO VIVO"</span>
                <Show when=move || !viewers.get().is_empty()><span class="eyes" title=move || viewers.get().join(", ")><I n="eye" class="sm" />{move || viewers.get().len()}</span></Show>
                <span class="sp"></span>
                {(!mine).then(|| view! { <button class="ib" on:click=move |_| { muted.update(|m| *m = !*m); quiet(muted.get_untracked()) } aria-label="Som da transmissão" title="Som da transmissão">{move || view! { <I n=if muted.get() { "volume-off" } else { "volume" } class="sm" /> }}</button> })}
                <button class="ib" on:click=move |_| go_full() aria-label="Tela cheia" title="Tela cheia"><I n="expand" class="sm" /></button>
                <button class="ib" on:click=move |_| unwatch(c) aria-label="Parar de assistir" title="Parar de assistir"><I n="close" class="xs" /></button>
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn le_os_mudos_que_o_app_de_pc_guardou() {
        let raw = |t: &str| local_mutes(serde_json::from_str::<serde_json::Value>(t).unwrap().as_object().unwrap());
        let (muted, marks) = raw(r#"{"theme":1,"app":{"muted_peers":["7"],"muted_marks":{"7":[10,20]}}}"#);
        assert_eq!((muted, marks["7"]), (vec!["7".to_string()], (10, 20)));
        assert_eq!(raw(r#"{"app":{"muted_peers":["7"]}}"#).0, ["7"], "app antigo: sem a estadia");
        assert_eq!(raw(r#"{"theme":1}"#), Default::default());
    }

    #[test]
    fn silencia_so_quem_o_moderador_mutou_na_minha_call() {
        let v = |id, channel_id, forced_mic, forced_deaf| VoiceState {
            channel_id,
            user: User { id, username: String::new(), display_name: String::new(), role: Role::Member, avatar: None },
            forced_mic,
            forced_deaf,
            status: Default::default(),
            since: 0,
        };
        assert_eq!(silenced_in(&[v(1, 5, true, false), v(2, 5, false, false), v(3, 6, true, true), v(4, 5, false, true)], 5), ["1", "4"]);
    }
}
