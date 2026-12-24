//! Peças de tela reaproveitadas: avatar, barra de topo, interruptor, datas.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::state::{close_win, Ctx, Screen};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    pub(crate) async fn blob_url(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn hm(ms: f64, h24: bool) -> String;
    /// "Hoje", "Ontem" ou "12 de dezembro" (para separar os dias da conversa).
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = dayName)]
    pub fn day_name(ms: f64) -> String;
    /// Hora se foi hoje, "ontem" ou a data curta (lista de conversas).
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = shortWhen)]
    pub fn short_when(ms: f64, h24: bool) -> String;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn date(ms: f64) -> String;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn now() -> f64;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pickAndPut)]
    pub async fn pick_and_put(url: &str, token: &str, accept: &str) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pickAndSend)]
    pub async fn pick_and_send(base: &str, cid: Id, token: &str, content: &str) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub async fn download(url: &str, token: &str, name: &str) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn pref(k: &str, d: &str) -> String;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = setPref)]
    pub fn set_pref(k: &str, v: &str);
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = askNotify)]
    pub async fn ask_notify() -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = notifyState)]
    pub fn notify_state() -> String;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn notify(title: &str, body: &str, mention: bool);
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub async fn devices() -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = copy)]
    pub fn copy_text(t: &str);
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = focus)]
    pub fn focus(id: &str);
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = wrapSel)]
    pub fn wrap_sel(id: &str, mark: &str);
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = micTest)]
    pub async fn mic_test(on: bool) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = micLevel)]
    pub fn mic_level() -> f64;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = camPreview)]
    pub async fn cam_preview(id: &str, on: bool) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoVoice, js_name = switchDevice)]
    pub async fn switch_device(kind: &str, id: &str);
    #[wasm_bindgen(js_namespace = NovinhoVoice, js_name = setVolume)]
    pub fn set_volume(v: f64);
}

pub use crate::icons::{I, IOn};

/// Tela larga (computador): a partir daqui as telas viram janelas no meio.
pub fn wide() -> bool {
    web_sys::window().and_then(|w| w.inner_width().ok()).and_then(|v| v.as_f64()).unwrap_or(0.0) >= 900.0
}

/// Mesma paleta e mesma conta do app de PC, para a pessoa ter a mesma cor nos dois.
const PALETTE: [&str; 8] = ["#5865f2", "#3ba55d", "#eb459e", "#faa81a", "#ed4245", "#1abc9c", "#9b59b6", "#e67e22"];

/// Cor da foto sem imagem: a que a pessoa escolheu no app ou a automática.
pub fn color_of(c: Ctx, id: Id) -> String {
    let chosen = c.colors.with(|v| v.iter().find(|x| x.user_id == id).map(|x| x.avatar.clone()));
    chosen.filter(|h| !h.is_empty()).unwrap_or_else(|| PALETTE[((id as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) >> 61) as usize].into())
}

pub fn initials(name: &str) -> String {
    let mut it = name.split_whitespace().filter_map(|w| w.chars().next());
    let a = it.next();
    let b = it.next();
    match (a, b) {
        (Some(a), Some(b)) => format!("{a}{b}").to_uppercase(),
        (Some(a), None) => a.to_uppercase().to_string(),
        _ => "?".into(),
    }
}

/// Foto de perfil (ou iniciais) com a bolinha de status opcional.
#[component]
pub fn Av(c: Ctx, id: Id, name: String, #[prop(default = 40)] size: u32, #[prop(optional)] status: bool) -> impl IntoView {
    let url = RwSignal::new(String::new());
    Effect::new(move |_| {
        let ver = c.av_ver.get();
        let (tok, base) = (c.tok(), c.base_url());
        spawn_local(async move {
            if let Ok(v) = blob_url(&format!("{base}/users/{id}/avatar"), &tok, ver).await {
                url.set(v.as_string().unwrap_or_default());
            }
        });
    });
    let init = initials(&name);
    // moldura e foto quadrada (VIP), iguais às do app de PC
    let look = move || {
        let un = c.members.get().iter().find(|m| m.user.id == id).map(|m| m.user.username.to_lowercase())
            .or_else(|| c.user.get().filter(|u| u.id == id).map(|u| u.username.to_lowercase()))?;
        c.frames.get().into_iter().find(|f| f.username.to_lowercase() == un)
    };
    let style = move || {
        let sq = look().is_some_and(|f| f.square);
        format!("width:{size}px;height:{size}px;font-size:{}px;background:{};border-radius:{}", size * 2 / 5, color_of(c, id), if sq { "22%" } else { "50%" })
    };
    let ring = move || look().filter(|f| f.frame > 0).map(|f| {
        let col = match f.frame { 1 => "#f0b232".to_string(), 2 => "#22d3ee".into(), 3 => "#ff5c9d".into(), 4 => "#23a559".into(), _ => f.color.clone() };
        let w = ((size as f64) * 0.07).max(2.0);
        (f.frame == 5, format!("border-width:{w:.1}px;border-color:{col};border-radius:{}", if f.square { "22%" } else { "50%" }))
    });
    view! {
        <span class="avw" style=move || if look().is_some_and(|f| f.square) { "border-radius:22%" } else { "" }>
            <span class="av" style=style>
                {move || if url.get().is_empty() { init.clone().into_any() } else { view! { <img src=url.get() alt="" /> }.into_any() }}
            </span>
            {move || ring().map(|(rgb, st)| view! { <span class="avf" class:rgb=rgb style=st></span> })}
            {status.then(|| view! { <span class="st" class:on=move || c.online.get().contains(&id)></span> })}
            {move || crown_of(c, id, "photo").map(|k| view! { <span class="avcrown"><I n=k class="xs" /></span> })}
        </span>
    }
}

/// Foto do servidor (só a foto, sem texto).
#[component]
pub fn GuildIcon(c: Ctx, #[prop(default = 48)] size: u32) -> impl IntoView {
    let url = RwSignal::new(String::new());
    Effect::new(move |_| {
        let Some(g) = c.guild.get() else { return };
        if g.icon_at == 0 {
            url.set(String::new());
            return;
        }
        let (tok, base) = (c.tok(), c.base_url());
        spawn_local(async move {
            if let Ok(v) = blob_url(&format!("{base}/guilds/{}/icon", g.id), &tok, g.icon_at as u32).await {
                url.set(v.as_string().unwrap_or_default());
            }
        });
    });
    let style = format!("width:{size}px;height:{size}px;font-size:{}px;border-radius:calc({}px*var(--k))", size * 2 / 5, size * 3 / 10);
    view! {
        <span class="gi" style=style>
            {move || if url.get().is_empty() {
                c.guild.get().map(|g| initials(&g.name)).unwrap_or_else(|| "N".into()).into_any()
            } else { view! { <img src=url.get() alt="" /> }.into_any() }}
        </span>
    }
}

/// Capa do servidor (imagem larga); sem capa mostra um degradê da cor principal.
#[component]
pub fn GuildBanner(c: Ctx) -> impl IntoView {
    let url = RwSignal::new(String::new());
    Effect::new(move |_| {
        let Some(g) = c.guild.get() else { return };
        if g.banner_at == 0 {
            url.set(String::new());
            return;
        }
        let (tok, base) = (c.tok(), c.base_url());
        spawn_local(async move {
            if let Ok(v) = blob_url(&format!("{base}/guilds/{}/banner", g.id), &tok, g.banner_at as u32).await {
                url.set(v.as_string().unwrap_or_default());
            }
        });
    });
    view! {
        <div class="srvbanner">
            {move || (!url.get().is_empty()).then(|| view! { <img src=url.get() alt="" /> })}
        </div>
    }
}

/// Topo das páginas da janela de Configurações: título, uma frase e o X.
/// No celular aparece a seta de voltar (`back`: por padrão, a lista das Configurações).
#[component]
pub fn WinHead(c: Ctx, #[prop(into)] title: Signal<String>, #[prop(into)] sub: Signal<String>, #[prop(optional)] back: Option<Callback<()>>, #[prop(optional)] children: Option<Children>) -> impl IntoView {
    let go = move |_| match back {
        Some(b) => b.run(()),
        None => crate::state::guard(c, move || c.screen.set(Screen::Settings)),
    };
    view! {
        <header class="wh">
            <button class="ib back" on:click=go aria-label="Voltar"><I n="arrow-left" /></button>
            <h2>{move || title.get()}<small>{move || sub.get()}</small></h2>
            {children.map(|ch| ch())}
            <button class="ib x" on:click=move |_| close_win(c) aria-label="Fechar"><I n="close" class="xs" /></button>
        </header>
    }
}

#[component]
pub fn Toggle(on: RwSignal<bool>, #[prop(optional)] after: Option<Callback<()>>) -> impl IntoView {
    view! {
        <button type="button" class="sw" class:on=move || on.get() on:click=move |_| { on.update(|v| *v = !*v); if let Some(a) = after { a.run(()) } } aria-pressed=move || on.get().to_string()></button>
    }
}

/// Linha com texto à esquerda e interruptor à direita.
#[component]
pub fn SwRow(#[prop(into)] t: String, #[prop(optional, into)] d: String, on: RwSignal<bool>, #[prop(optional)] after: Option<Callback<()>>) -> impl IntoView {
    view! {
        <div class="tr"><span>{t}{(!d.is_empty()).then(|| view! { <small>{d}</small> })}</span>
            {match after { Some(a) => view! { <Toggle on=on after=a /> }.into_any(), None => view! { <Toggle on=on /> }.into_any() }}</div>
    }
}

/// Botões lado a lado, um escolhido por vez.
#[component]
pub fn Seg(#[prop(into)] opts: Signal<Vec<String>>, #[prop(into)] v: Signal<usize>, on: Callback<usize>) -> impl IntoView {
    view! {
        <div class="seg">{move || opts.get().into_iter().enumerate().map(|(i, t)| view! {
            <button type="button" class:on=move || v.get() == i on:click=move |_| on.run(i)>{t}</button>
        }).collect_view()}</div>
    }
}

/// Atalho para listas fixas do `Seg`.
pub fn opts<const N: usize>(o: [&str; N]) -> Vec<String> {
    o.iter().map(|s| s.to_string()).collect()
}

/// Caixa com título e uma frase curta. `vip` = a permissão que libera (sem ela, fica travada).
#[component]
pub fn Bx(c: Ctx, #[prop(into)] t: String, #[prop(optional, into)] d: String, #[prop(optional)] vip: &'static str, children: Children) -> impl IntoView {
    let locked = move || !vip.is_empty() && !c.perm(vip);
    view! {
        <div class="bx" class:locked=locked>
            <h4>{t}{(!vip.is_empty()).then(|| view! { <span class="vip">"VIP"</span> })}</h4>
            {(!d.is_empty()).then(|| view! { <p class="d">{d}</p> })}
            <div class="c" inert=locked>{children()}</div>
            {move || locked().then(|| view! { <p class="d lk1"><I n="lock" class="xs" />"Vantagem VIP: peça a um admin."</p> })}
        </div>
    }
}

/// Barra que aparece embaixo quando há mudanças por salvar.
#[component]
pub fn SaveBar(c: Ctx, on_undo: Callback<()>, on_save: Callback<()>) -> impl IntoView {
    view! {
        <Show when=move || c.dirty.get()>
            <div class="save"><span><span class="lg">"Você tem alterações que não foram salvas."</span><span class="sm1">"Alterações não salvas"</span></span>
                <button type="button" class="sbt pl" on:click=move |_| on_undo.run(())>"Desfazer"</button>
                <button type="button" class="sbt y" on:click=move |_| on_save.run(())><span class="lg">"Salvar alterações"</span><span class="sm1">"Salvar"</span></button></div>
        </Show>
    }
}

/// Cor do cargo mais alto da pessoa (menor posição) — usada no nome na lista de membros.
pub fn top_role(c: Ctx, m: &MemberInfo) -> Option<RoleDef> {
    let roles = c.roles.get();
    let mine: Vec<RoleDef> = m.roles.iter().filter_map(|id| roles.iter().find(|r| r.id == *id).cloned()).collect();
    // "Membro" (cargo base) só vale sozinho; com outro cargo, manda o outro
    let special: Vec<&RoleDef> = mine.iter().filter(|r| r.base != "member").collect();
    if special.is_empty() { mine.first().cloned() } else { special.into_iter().min_by_key(|r| r.position).cloned() }
}

pub fn member_name_color(c: Ctx, id: Id) -> String {
    let members = c.members.get();
    members
        .iter()
        .find(|m| m.user.id == id)
        .and_then(|m| top_role(c, m))
        // no tema claro a cor do cargo escurece um pouco, para dar para ler no fundo branco (--nmp)
        .map(|r| format!("color-mix(in srgb,{},#000 var(--nmp,0%))", r.color))
        .unwrap_or_else(|| "inherit".into())
}

/// Ícone da coroa se `id` é o Dono supremo e a coroa está na posição `pos` ("after", "before" ou "photo").
pub fn crown_of(c: Ctx, id: Id, pos: &str) -> Option<&'static str> {
    let k = c.crown.get()?;
    if k.user_id != id || k.pos != pos {
        return None;
    }
    // a coroa do dono é sempre a cheia, como as outras formas
    ["crown", "star", "diamond", "bolt", "heart"].into_iter().find(|x| *x == k.icon).map(|x| if x == "crown" { "crown-fill" } else { x })
}

/// Nome com a coroa do Dono supremo antes ou depois, como no app de PC.
#[component]
pub fn CName(c: Ctx, id: Id, name: String) -> impl IntoView {
    view! {
        {move || crown_of(c, id, "before").map(|k| view! { <I n=k class="xs crown" /> })}
        // sempre o nome atual da pessoa (troca na hora quando ela renomeia)
        {move || c.members.with(|v| v.iter().find(|m| m.user.id == id).map(|m| m.user.display_name.clone())).unwrap_or_else(|| name.clone())}
        {move || crown_of(c, id, "after").map(|k| view! { <I n=k class="xs crown" /> })}
    }
}

/// Campo de número com botões − e + do próprio Novinho (sem as setinhas do navegador).
#[component]
pub fn Stepper(#[prop(into)] label: String, v: RwSignal<String>, min: i64, max: i64) -> impl IntoView {
    let get = move || v.get_untracked().trim().parse::<i64>().unwrap_or(min);
    let step = move |d: i64| v.set((get() + d).clamp(min, max).to_string());
    let at_min = move || v.get().trim().parse::<i64>().unwrap_or(min) <= min;
    let at_max = move || v.get().trim().parse::<i64>().unwrap_or(min) >= max;
    view! {
        <div class="stepper">
            <span class="lbx">{label}</span>
            <div class="stp">
                <button type="button" on:click=move |_| step(-1) aria-label="Diminuir" disabled=at_min>"−"</button>
                <input inputmode="numeric" prop:value=move || v.get()
                    on:input=move |e| v.set(event_target_value(&e).chars().filter(|ch| ch.is_ascii_digit()).collect())
                    on:blur=move |_| v.set(get().clamp(min, max).to_string()) />
                <button type="button" on:click=move |_| step(1) aria-label="Aumentar" disabled=at_max>"+"</button>
            </div>
        </div>
    }
}

fn hex_to_hsv(h: &str) -> (f64, f64, f64) {
    let p = |i: usize| u8::from_str_radix(h.get(i..i + 2).unwrap_or("00"), 16).unwrap_or(0) as f64 / 255.0;
    let (r, g, b) = (p(1), p(3), p(5));
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let hue = if d == 0.0 { 0.0 } else if mx == r { 60.0 * (((g - b) / d) % 6.0) } else if mx == g { 60.0 * ((b - r) / d + 2.0) } else { 60.0 * ((r - g) / d + 4.0) };
    ((hue + 360.0) % 360.0, if mx == 0.0 { 0.0 } else { d / mx }, mx)
}

fn hsv_to_hex(h: f64, s: f64, v: f64) -> String {
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as i32 { 0 => (c, x, 0.0), 1 => (x, c, 0.0), 2 => (0.0, c, x), 3 => (0.0, x, c), 4 => (x, 0.0, c), _ => (c, 0.0, x) };
    let t = |f: f64| ((f + m) * 255.0).round().clamp(0.0, 255.0) as u8;
    format!("#{:02x}{:02x}{:02x}", t(r), t(g), t(b))
}

/// Posição (0 a 1) do ponteiro dentro do elemento; segura o ponteiro para o arraste seguir fora dele.
fn rel_pos(e: &leptos::ev::PointerEvent, capture: bool) -> (f64, f64) {
    let Some(el) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) else { return (0.0, 0.0) };
    if capture { let _ = el.set_pointer_capture(e.pointer_id()); }
    let r = el.get_bounding_client_rect();
    (((e.client_x() as f64 - r.left()) / r.width()).clamp(0.0, 1.0), ((e.client_y() as f64 - r.top()) / r.height()).clamp(0.0, 1.0))
}

/// Escolha de cor do Novinho: cores prontas e "outra cor", que abre a área com bolinha arrastável,
/// a faixa de tons e o código (sem a janela de cores do sistema). `compact` = só um "+" no fim da fila.
#[component]
pub fn ColorPick(v: RwSignal<String>, #[prop(optional)] compact: bool, #[prop(optional)] children: Option<Children>) -> impl IntoView {
    const COLS: [&str; 8] = ["#f5b324", "#ef4444", "#ec4899", "#8b5cf6", "#6366f1", "#0ea5e9", "#14b8a6", "#22c55e"];
    let hex = RwSignal::new(v.get_untracked());
    let open = RwSignal::new(false);
    // cor em HSV enquanto arrasta; só grava (v) quando solta
    let hsv = RwSignal::new(hex_to_hsv(&v.get_untracked()));
    let drag = RwSignal::new(0u8); // 1 área, 2 faixa
    let at = RwSignal::new((0.0f64, 0.0f64));
    Effect::new(move |_| { let x = v.get(); hex.set(x.clone()); if drag.get_untracked() == 0 { hsv.set(hex_to_hsv(&x)) } });
    let live = move || { let (h, s, b) = hsv.get(); hsv_to_hex(h, s, b) };
    let set_hex = move |t: String| {
        let mut t = t.trim().to_string();
        if !t.starts_with('#') { t.insert(0, '#') }
        hex.set(t.clone());
        if t.len() == 7 && t[1..].chars().all(|ch| ch.is_ascii_hexdigit()) { v.set(t.to_lowercase()) }
    };
    let area_move = move |e: &leptos::ev::PointerEvent, cap: bool| { let (x, y) = rel_pos(e, cap); hsv.update(|c| { c.1 = x; c.2 = 1.0 - y }); hex.set(live()); };
    let hue_move = move |e: &leptos::ev::PointerEvent, cap: bool| { let (x, _) = rel_pos(e, cap); hsv.update(|c| c.0 = (x * 360.0).min(359.9)); hex.set(live()); };
    let release = move |_| { if drag.get_untracked() != 0 { drag.set(0); v.set(live()) } };
    // clicar fora fecha a janelinha sem "gastar" o clique (o botão clicado, como Salvar, funciona de primeira)
    let outside = window_event_listener(leptos::ev::pointerdown, move |e| {
        if !open.get_untracked() { return }
        let inside = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).is_some_and(|el| el.closest(".cpop, .cnow").ok().flatten().is_some());
        if !inside { open.set(false) }
    });
    on_cleanup(move || outside.remove());
    let toggle = move |e: leptos::ev::MouseEvent| {
        // a janelinha fica por cima de tudo (fixa na tela), logo abaixo do botão, sem ser cortada
        if let Some(el) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
            let r = el.get_bounding_client_rect();
            let (vw, vh) = web_sys::window().map(|w| (w.inner_width().ok().and_then(|v| v.as_f64()).unwrap_or(1280.0), w.inner_height().ok().and_then(|v| v.as_f64()).unwrap_or(800.0))).unwrap_or((1280.0, 800.0));
            let x = r.left().min(vw - 296.0).max(8.0);
            let y = if r.bottom() + 290.0 > vh { (r.top() - 290.0).max(8.0) } else { r.bottom() + 8.0 };
            at.set((x, y));
        }
        open.update(|o| *o = !*o)
    };
    let other = move || { let x = v.get(); !x.is_empty() && !COLS.iter().any(|c| c.eq_ignore_ascii_case(&x)) };
    view! {
        <div class="cpick">
            <div class="cols">
                {COLS.into_iter().map(|c| view! {
                    <button type="button" style=format!("--c:{c}") class:on=move || v.get().eq_ignore_ascii_case(c) on:click=move |_| v.set(c.to_string()) aria-label=c></button>
                }).collect_view()}
                {compact.then(|| view! { <button type="button" class="pl cnow" class:on=other style=move || if other() { format!("--c:{}", v.get()) } else { "--c:transparent".into() } on:click=toggle aria-label="Escolher outra cor" title="Escolher outra cor"><I n="plus" class="xs" /></button> })}
            </div>
            <div class="chex">
                {(!compact).then(|| view! { <button type="button" class="sbt cnow" on:click=toggle>
                    {move || if other() { view! { <i class="cdot" style=format!("background:{}", v.get())></i> }.into_any() } else { view! { <I n="palette" class="xs" /> }.into_any() }}"Escolher outra cor"</button> })}
                {children.map(|ch| ch())}
                <Show when=move || open.get()>
                    <div class="cpop" style=move || { let (x, y) = at.get(); format!("left:{x:.0}px;top:{y:.0}px") }>
                        <div class="sv" style=move || format!("--h:{}", hsv.get().0)
                            on:pointerdown=move |e| { drag.set(1); area_move(&e, true) }
                            on:pointermove=move |e| if drag.get_untracked() == 1 { area_move(&e, false) }
                            on:pointerup=release on:pointercancel=release>
                            <b style=move || { let (_, s, b) = hsv.get(); format!("left:{:.2}%;top:{:.2}%;background:{}", s * 100.0, (1.0 - b) * 100.0, live()) }></b>
                        </div>
                        <div class="hue"
                            on:pointerdown=move |e| { drag.set(2); hue_move(&e, true) }
                            on:pointermove=move |e| if drag.get_untracked() == 2 { hue_move(&e, false) }
                            on:pointerup=release on:pointercancel=release>
                            <b style=move || { let h = hsv.get().0; format!("left:{:.2}%;background:hsl({h:.0},100%,50%)", h / 3.6) }></b>
                        </div>
                        <div class="crow">
                            <i style=move || format!("background:{}", live())></i>
                            <input maxlength="7" prop:value=move || hex.get() on:input=move |e| set_hex(event_target_value(&e)) />
                        </div>
                    </div>
                </Show>
            </div>
        </div>
    }
}

/// Lista de opções do Novinho (sem a caixa de seleção do sistema). `opts` = (valor, texto).
#[component]
pub fn Dropdown(v: RwSignal<String>, #[prop(into)] opts: Signal<Vec<(String, String)>>, on_pick: Callback<String>) -> impl IntoView {
    let open = RwSignal::new(false);
    let cur = move || { let x = v.get(); opts.get().into_iter().find(|o| o.0 == x).map(|o| o.1).unwrap_or_else(|| opts.get().first().map(|o| o.1.clone()).unwrap_or_default()) };
    view! {
        <div class="dd" class:open=move || open.get()>
            <button type="button" class="ddb" on:click=move |_| open.update(|o| *o = !*o)><span>{cur}</span><I n="angle-small-down" class="sm" /></button>
            <Show when=move || open.get()>
                <div class="ddshade" on:click=move |_| open.set(false)></div>
                <div class="ddl">
                    {move || opts.get().into_iter().map(|(k, t)| { let k2 = k.clone(); let k3 = k.clone(); view! {
                        <button type="button" class:on=move || v.get() == k2 on:click=move |_| { open.set(false); v.set(k3.clone()); on_pick.run(k3.clone()) }>{t}</button>
                    }}).collect_view()}
                </div>
            </Show>
        </div>
    }
}

/// Ícone de onde a pessoa está na call: celular ou computador (site). App de PC não mostra nada.
pub fn plat_icon(p: &str, class: &'static str) -> Option<impl IntoView> {
    let (n, t) = match p {
        "mobile" => ("mobile", "No celular"),
        "pc" | "web" => ("laptop", "No computador"),
        _ => return None,
    };
    Some(view! { <span class="plat" title=t><I n=n class=class /></span> })
}
