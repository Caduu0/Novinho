//! Peças de tela reaproveitadas: avatar, barra de topo, interruptor, datas.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::state::{close_win, Ctx, Screen};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    async fn blob_url(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoUI)]
    pub fn hm(ms: f64, h24: bool) -> String;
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

pub use crate::icons::I;

/// Tela larga (computador): a partir daqui as telas viram janelas no meio.
pub fn wide() -> bool {
    web_sys::window().and_then(|w| w.inner_width().ok()).and_then(|v| v.as_f64()).unwrap_or(0.0) >= 900.0
}

const PALETTE: [&str; 8] = ["#e0a82e", "#e24d3f", "#1fb58a", "#9b59b6", "#3b9ae1", "#17b4cf", "#ec4899", "#6366f1"];

pub fn color_of(id: Id) -> &'static str {
    PALETTE[(id.unsigned_abs() as usize / 7) % PALETTE.len()]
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
    let style = format!("width:{size}px;height:{size}px;font-size:{}px;background:{}", size * 2 / 5, color_of(id));
    view! {
        <span class="avw">
            <span class="av" style=style>
                {move || if url.get().is_empty() { init.clone().into_any() } else { view! { <img src=url.get() alt="" /> }.into_any() }}
            </span>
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
    let style = format!("width:{size}px;height:{size}px;font-size:{}px;background:linear-gradient(135deg,var(--accent),#f97316)", size * 2 / 5);
    view! {
        <span class="av sq" style=style>
            {move || if url.get().is_empty() {
                c.guild.get().map(|g| initials(&g.name)).unwrap_or_else(|| "N".into()).into_any()
            } else { view! { <img src=url.get() alt="" /> }.into_any() }}
        </span>
    }
}

/// Barra de topo das telas/janelas. `back` = Home volta para onde estava (no PC vira o X da janela).
#[component]
pub fn Top(c: Ctx, title: String, #[prop(optional)] sub: Option<String>, back: Screen) -> impl IntoView {
    let root = matches!(back, Screen::Home | Screen::Chat);
    view! {
        <div class="top" class:root=root>
            <button class="ib back" on:click=move |_| if root { close_win(c) } else { c.screen.set(back) } aria-label="Voltar"><I n="arrow-left" /></button>
            <h2>{title}{sub.map(|s| view! { <small>{s}</small> })}</h2>
            {root.then(|| view! { <button class="ib x" on:click=move |_| close_win(c) aria-label="Fechar"><I n="close" class="sm" /></button> })}
        </div>
    }
}

#[component]
pub fn Toggle(on: RwSignal<bool>, #[prop(optional)] after: Option<Callback<()>>) -> impl IntoView {
    view! {
        <button class="toggle" class:on=move || on.get() on:click=move |_| { on.update(|v| *v = !*v); if let Some(a) = after { a.run(()) } } aria-pressed=move || on.get().to_string()></button>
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
        .map(|r| r.color)
        .unwrap_or_else(|| "inherit".into())
}

/// Ícone da coroa se `id` é o Dono supremo e a coroa está na posição `pos` ("after", "before" ou "photo").
pub fn crown_of(c: Ctx, id: Id, pos: &str) -> Option<&'static str> {
    let k = c.crown.get()?;
    if k.user_id != id || k.pos != pos {
        return None;
    }
    ["crown", "star", "diamond", "bolt", "heart"].into_iter().find(|x| *x == k.icon)
}

/// Nome com a coroa do Dono supremo antes ou depois, como no app de PC.
#[component]
pub fn CName(c: Ctx, id: Id, name: String) -> impl IntoView {
    view! {
        {move || crown_of(c, id, "before").map(|k| view! { <I n=k class="xs crown" /> })}
        {name}
        {move || crown_of(c, id, "after").map(|k| view! { <I n=k class="xs crown" /> })}
    }
}
