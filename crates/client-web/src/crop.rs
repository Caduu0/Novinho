//! Recorte antes de aplicar: foto de perfil (círculo), foto do servidor (quadrado arredondado)
//! e banner (retângulo). Arrastar enquadra; barra, rodinha do mouse ou pinça dão zoom.
use leptos::prelude::*;
use leptos::task::spawn_local;
use wasm_bindgen::prelude::*;

use crate::state::Ctx;
use crate::ui::{wide, I};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pickForCrop)]
    async fn pick_for_crop(accept: &str) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pickedBytes)]
    async fn picked_bytes() -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = putBytes)]
    async fn put_bytes(url: &str, token: &str, bytes: js_sys::Uint8Array) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = cropPut)]
    #[allow(clippy::too_many_arguments)]
    async fn crop_put(url: &str, token: &str, sx: f64, sy: f64, sw: f64, sh: f64, ow: f64, oh: f64, jpeg: bool) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = cropDone)]
    fn crop_done();
}

#[derive(Clone, Copy, PartialEq)]
pub enum Shape {
    Avatar,
    Server,
    Banner,
}

#[derive(Clone)]
pub struct CropReq {
    pub url: String,
    pub src: String,
    pub w: f64,
    pub h: f64,
    pub shape: Shape,
    pub gif: bool,
    pub done: Callback<()>,
}

/// Escolhe a imagem e abre a janela de recorte (o GIF é recortado quadro a quadro e continua animado).
pub async fn pick_crop(c: Ctx, url: String, shape: Shape, done: Callback<()>) {
    let accept = match shape {
        Shape::Server => "image/png,image/jpeg,image/gif,image/webp,image/svg+xml,.svg",
        _ => "image/png,image/jpeg,image/gif,image/webp,image/svg+xml,.svg",
    };
    let r = pick_for_crop(accept).await.as_string().unwrap_or_default();
    if r == "cancel" || r.is_empty() { return }
    if let Some(e) = r.strip_prefix("err|") { return c.fail(e.to_string()) }
    let gif = r.starts_with("gif|");
    let mut it = r.splitn(4, '|').skip(1);
    let (Some(w), Some(h), Some(src)) = (it.next().and_then(|x| x.parse::<f64>().ok()), it.next().and_then(|x| x.parse::<f64>().ok()), it.next().map(str::to_string)) else { return };
    c.crop.set(Some(CropReq { url, src, w, h, shape, gif, done }));
}

/// Recorta o GIF escolhido e envia; "" ok ou erro.
async fn gif_put(url: &str, token: &str, shape: Shape, area: novinho_gifcrop::Area) -> String {
    let raw = js_sys::Uint8Array::new(&picked_bytes().await).to_vec();
    let guild = url.contains("/guilds/");
    let sizes: &[(u32, u32)] = match (shape, guild) {
        (Shape::Banner, true) => &[(960, 320), (720, 240), (540, 180), (420, 140)],
        (Shape::Banner, false) => &[(680, 227), (510, 170), (400, 133)],
        (_, true) => &[(320, 320), (256, 256), (192, 192), (128, 128)],
        _ => &[(256, 256), (192, 192), (128, 128)],
    };
    match novinho_gifcrop::crop(&raw, area, sizes, if guild { 4 } else { 2 } * 1024 * 1024) {
        Ok(v) => put_bytes(url, token, js_sys::Uint8Array::from(&v[..])).await.as_string().unwrap_or_default(),
        Err(e) => e,
    }
}

#[component]
pub fn CropWin(c: Ctx, req: CropReq) -> impl IntoView {
    let pc = wide();
    let (w, h, shape) = (req.w, req.h, req.shape);
    // área de enquadrar e o furo do recorte (px)
    let (stw, sth) = if pc { (420.0, 360.0) } else { (web_sys::window().and_then(|x| x.inner_width().ok()).and_then(|v| v.as_f64()).unwrap_or(390.0).min(480.0) - 36.0, 300.0) };
    let (hw, hh) = match shape {
        Shape::Banner => { let bw = (stw - 40.0).min(380.0); (bw, bw / 3.0) }
        _ => { let s = if pc { 260.0 } else { (stw - 80.0).min(240.0) }; (s, s) }
    };
    let (hx, hy) = ((stw - hw) / 2.0, (sth - hh) / 2.0);
    let base = (hw / w).max(hh / h); // escala mínima: a imagem cobre o recorte
    let zoom = RwSignal::new(1.0f64);
    // posição da imagem em relação ao canto do recorte (sempre <= 0 e cobrindo o recorte)
    let off = RwSignal::new(((hw - w * base) / 2.0, (hh - h * base) / 2.0));
    let clamp = move |(ox, oy): (f64, f64), z: f64| {
        let s = base * z;
        (ox.clamp(hw - w * s, 0.0), oy.clamp(hh - h * s, 0.0))
    };
    // zoom mantendo o centro do recorte no mesmo ponto da imagem
    let set_zoom = move |nz: f64| {
        let nz = nz.clamp(1.0, 5.0);
        let z = zoom.get_untracked();
        let (ox, oy) = off.get_untracked();
        let (cx, cy) = ((hw / 2.0 - ox) / (base * z), (hh / 2.0 - oy) / (base * z));
        let s = base * nz;
        zoom.set(nz);
        off.set(clamp((hw / 2.0 - cx * s, hh / 2.0 - cy * s), nz));
    };
    // arrastar (1 dedo/mouse) e pinça (2 dedos)
    let pts = StoredValue::new(Vec::<(i32, f64, f64)>::new());
    let last = StoredValue::new((0.0f64, 0.0f64, 0.0f64)); // x, y, distância da pinça
    let gesture = move || {
        let p = pts.get_value();
        match p.len() {
            1 => (p[0].1, p[0].2, 0.0),
            n if n >= 2 => ((p[0].1 + p[1].1) / 2.0, (p[0].2 + p[1].2) / 2.0, ((p[0].1 - p[1].1).powi(2) + (p[0].2 - p[1].2).powi(2)).sqrt()),
            _ => (0.0, 0.0, 0.0),
        }
    };
    let busy = RwSignal::new(false);
    let close = move || { crop_done(); c.crop.set(None) };
    let done = req.done;
    let (url, gif) = (req.url.clone(), req.gif);
    let apply = move |_| {
        if busy.get_untracked() { return }
        busy.set(true);
        let s = base * zoom.get_untracked();
        let (ox, oy) = off.get_untracked();
        let (sx, sy, sw, sh) = (-ox / s, -oy / s, hw / s, hh / s);
        let (ow, oh): (f64, f64) = match shape { Shape::Banner => (960.0, 320.0), _ => (512.0, 512.0) };
        let url = url.clone();
        spawn_local(async move {
            let e = if gif {
                // deixa a tela mostrar "Aplicando…" antes de começar
                gloo_timers::future::TimeoutFuture::new(40).await;
                gif_put(&url, &c.tok(), shape, novinho_gifcrop::Area { x: sx, y: sy, w: sw, h: sh }).await
            } else {
                crop_put(&url, &c.tok(), sx, sy, sw, sh, ow, oh, shape == Shape::Banner).await.as_string().unwrap_or_default()
            };
            busy.set(false);
            if e.is_empty() { close(); done.run(()) } else { c.fail(e) }
        });
    };
    let radius = match shape { Shape::Avatar => "50%", Shape::Server => "22%", Shape::Banner => "10px" };
    let title = match shape { Shape::Avatar => "Ajustar foto de perfil", Shape::Server => "Ajustar foto do servidor", Shape::Banner => "Ajustar banner" };
    let src = req.src.clone();
    // prévia: a mesma imagem, na escala do tamanho pedido (a área de dentro da borda tem exatamente `size`)
    let prev = move |size: f64| {
        let k = size / hw;
        let s = base * zoom.get() * k;
        let (ox, oy) = off.get();
        format!("background-size:{:.1}px {:.1}px;background-position:{:.1}px {:.1}px", w * s, h * s, ox * k, oy * k)
    };
    let bg = format!("background-image:url({src})");
    let sizes: Vec<(f64, &str)> = match shape {
        Shape::Banner => vec![(if pc { 240.0 } else { 300.0 }, "Perfil")],
        Shape::Server => vec![(96.0, "Configurações"), (48.0, "Barra lateral")],
        Shape::Avatar => vec![(96.0, "Perfil"), (56.0, "Lista"), (34.0, "Chat")],
    };
    view! {
        <div class="mshade in top9 cropsh" on:click=move |_| close()>
            <div class="modal crop" class:sheet=!pc on:click=|e| e.stop_propagation()>
                <div class="crh"><h3>{title}<small>"Escolha a parte da imagem que vai aparecer."</small></h3>
                    <button class="ib" on:click=move |_| close() aria-label="Fechar"><I n="close" class="sm" /></button></div>
                <div class="crb">
                    <div class="crl">
                        <div class="crs" style=format!("width:{stw}px;height:{sth}px")
                            on:pointerdown=move |e| {
                                use wasm_bindgen::JsCast;
                                if let Some(el) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) { let _ = el.set_pointer_capture(e.pointer_id()); }
                                pts.update_value(|p| { p.retain(|x| x.0 != e.pointer_id()); p.push((e.pointer_id(), e.client_x() as f64, e.client_y() as f64)) });
                                last.set_value(gesture());
                            }
                            on:pointermove=move |e| {
                                if !pts.get_value().iter().any(|x| x.0 == e.pointer_id()) { return }
                                pts.update_value(|p| if let Some(x) = p.iter_mut().find(|x| x.0 == e.pointer_id()) { x.1 = e.client_x() as f64; x.2 = e.client_y() as f64 });
                                let (x, y, d) = gesture();
                                let (lx, ly, ld) = last.get_value();
                                if d > 0.0 && ld > 0.0 { set_zoom(zoom.get_untracked() * d / ld) }
                                let (ox, oy) = off.get_untracked();
                                off.set(clamp((ox + x - lx, oy + y - ly), zoom.get_untracked()));
                                last.set_value((x, y, d));
                            }
                            on:pointerup=move |e| { pts.update_value(|p| p.retain(|x| x.0 != e.pointer_id())); last.set_value(gesture()) }
                            on:pointercancel=move |e| { pts.update_value(|p| p.retain(|x| x.0 != e.pointer_id())); last.set_value(gesture()) }
                            on:wheel=move |e| { e.prevent_default(); set_zoom(zoom.get_untracked() * if e.delta_y() < 0.0 { 1.1 } else { 1.0 / 1.1 }) }>
                            <img src=req.src.clone() alt="" draggable="false" style=move || { let s = base * zoom.get(); let (ox, oy) = off.get(); format!("left:{:.1}px;top:{:.1}px;width:{:.1}px;height:{:.1}px", hx + ox, hy + oy, w * s, h * s) } />
                            <div class="crhole" style=format!("left:{hx}px;top:{hy}px;width:{hw}px;height:{hh}px;border-radius:{radius}")><i></i></div>
                            <span class="crhint"><I n="expand" class="sm" />"Arraste para enquadrar"</span>
                        </div>
                        <div class="crz">
                            <button class="ib" on:click=move |_| set_zoom(zoom.get_untracked() / 1.2) aria-label="Diminuir zoom"><I n="search" class="sm" /></button>
                            <input type="range" class="crr" min="1" max="5" step="0.01" prop:value=move || zoom.get().to_string()
                                style=move || format!("--p:{:.1}%", (zoom.get() - 1.0) / 4.0 * 100.0)
                                on:input=move |e| set_zoom(event_target_value(&e).parse().unwrap_or(1.0)) />
                            <button class="ib big" on:click=move |_| set_zoom(zoom.get_untracked() * 1.2) aria-label="Aumentar zoom"><I n="search" /></button>
                        </div>
                    </div>
                    <div class="crp">
                        <div class="lbl">"ASSIM VAI FICAR"</div>
                        <div class="crpv">
                            {
                                // todas as prévias na mesma caixa de altura: imagem centrada e rótulos na mesma linha
                                let ph = |sz: f64| if shape == Shape::Banner { sz / 3.0 } else { sz };
                                let boxh = sizes.iter().map(|(sz, _)| ph(*sz)).fold(0.0, f64::max) + 6.0; // + a borda de 3 px dos dois lados
                                sizes.into_iter().map(|(sz, l)| { let bg = bg.clone(); let hh2 = ph(sz); view! {
                                    <div class="pv"><span class="bx" style=format!("height:{boxh}px")><i style=move || format!("{bg};width:{sz}px;height:{hh2}px;border-radius:{radius};{}", prev(sz))></i></span><span class="pl">{l}</span></div>
                                } }).collect_view()
                            }
                        </div>
                    </div>
                </div>
                <div class="crf">
                    <button class="btn alt" on:click=move |_| close()>"Cancelar"</button>
                    <button class="btn" on:click=apply prop:disabled=move || busy.get()>{move || if busy.get() { "Aplicando…" } else { "Aplicar" }}</button>
                </div>
            </div>
        </div>
    }
}
