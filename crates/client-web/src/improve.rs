//! Aba Melhorias do painel: caderno de pedidos em lotes, igual ao app de PC
//! (balões com prints, editar pedido já enviado, anexar e colar prints, lotes aplicados recolhíveis).
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::state::Ctx;
use crate::ui::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    async fn blob_url5(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pickPending)]
    async fn pick_pending() -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pendList)]
    fn pend_list() -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pastePending)]
    fn paste_pending(ev: &JsValue) -> bool;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = dropPending)]
    fn drop_pending(id: u32);
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = uploadPending)]
    async fn upload_pending(url: &str, token: &str) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pickAndPost)]
    async fn pick_and_post(url: &str, token: &str) -> JsValue;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = grabClip)]
    fn grab_clip(ev: &JsValue) -> u32;
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = postGrabbed)]
    async fn post_grabbed(url: &str, token: &str) -> JsValue;
}

/// Lista de prints ainda não enviados (id, endereço local da imagem).
fn pend_vec(v: JsValue) -> Vec<(u32, String)> {
    serde_json::from_str(&v.as_string().unwrap_or_default()).unwrap_or_default()
}

/// Ctrl+B, Ctrl+I e Ctrl+U formatam o texto escolhido.
fn fmt_key(e: &leptos::ev::KeyboardEvent, id: &str) {
    if !(e.ctrl_key() || e.meta_key()) { return }
    let m = match e.key().to_lowercase().as_str() { "b" => "**", "i" => "*", "u" => "__", _ => return };
    e.prevent_default();
    wrap_sel(id, m);
}

#[component]
fn Thumb(c: Ctx, f: ImprovementFile, zoom: RwSignal<String>, #[prop(optional)] remove: Option<Callback<()>>) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let (tok, base, id) = (c.tok(), c.base_url(), f.id);
    spawn_local(async move {
        if let Ok(v) = blob_url5(&format!("{base}/admin/improvement-files/{id}"), &tok, 0).await {
            let _ = url.try_set(v.as_string().unwrap_or_default());
        }
    });
    view! {
        <div class="ithumb">
            <button class="ith" on:click=move |_| zoom.set(url.get_untracked()) aria-label="Ampliar print">
                <Show when=move || !url.get().is_empty() fallback=|| view! { <span class="ph">"…"</span> }><img src=move || url.get() alt="" /></Show>
            </button>
            {remove.map(|r| view! { <button class="ix" on:click=move |_| r.run(()) aria-label="Tirar print"><I n="close" class="xs" /></button> })}
        </div>
    }
}

/// Bug ou Melhoria, com o interruptor de Urgente ao lado (os mesmos cinco tipos do app de PC).
#[component]
fn Kind(v: RwSignal<String>) -> impl IntoView {
    let bug = move || v.get().starts_with("bug");
    let urg = move || v.get().contains("urgente");
    let set = move |bug: bool, urg: bool| v.set(match (bug, urg) { (true, true) => "bug_urgente", (true, false) => "bug", (false, true) => "urgente", _ => "melhoria" }.to_string());
    view! {
        <div class="row knd"><Seg opts=opts(["Bug", "Melhoria"]) v=Signal::derive(move || !bug() as usize) on=Callback::new(move |i| set(i == 0, untrack(urg))) />
            <span class="row urg">"Urgente"<button type="button" class="sw" class:on=urg aria-label="Urgente" on:click=move |_| set(untrack(bug), !untrack(urg))></button></span></div>
    }
}

/// Etiquetas do pedido: tipo e, se for o caso, Urgente.
fn tags(k: &str) -> impl IntoView {
    let urg = k.contains("urgente");
    view! {
        {if k.starts_with("bug") { view! { <span class="tg">"Bug"</span> } } else { view! { <span class="tg b">"Melhoria"</span> } }}
        {urg.then(|| view! { <span class="tg">"Urgente"</span> })}
    }
}

#[component]
fn FmtBar(#[prop(into)] target: String) -> impl IntoView {
    let (a, b, d) = (target.clone(), target.clone(), target);
    view! {
        <div class="fmt ifmt">
            <button type="button" on:pointerdown=|e| e.prevent_default() on:click=move |_| wrap_sel(&a, "**") aria-label="Negrito"><b>"B"</b></button>
            <button type="button" on:pointerdown=|e| e.prevent_default() on:click=move |_| wrap_sel(&b, "*") aria-label="Itálico"><i>"I"</i></button>
            <button type="button" on:pointerdown=|e| e.prevent_default() on:click=move |_| wrap_sel(&d, "__") aria-label="Sublinhado"><u>"U"</u></button>
        </div>
    }
}

#[component]
pub fn ImproveTab(c: Ctx) -> impl IntoView {
    let data = RwSignal::new(None::<ImprovementsList>);
    let body = RwSignal::new(String::new());
    let kind = RwSignal::new("melhoria".to_string());
    let area = RwSignal::new(String::new());
    let pend = RwSignal::new(pend_vec(pend_list()));
    let busy = RwSignal::new(false);
    let tab = RwSignal::new(0usize); // 0 abertos, 1 aplicados
    let zoom = RwSignal::new(String::new());
    // edição de um pedido já enviado
    let edit_id = RwSignal::new(0 as Id);
    let e_body = RwSignal::new(String::new());
    let e_kind = RwSignal::new(String::new());
    let e_area = RwSignal::new(String::new());
    // pedido que espera a confirmação para excluir
    let ask = RwSignal::new(0 as Id);
    let reload = move || spawn_local(async move {
        match c.api().improvements().await { Ok(v) => data.set(Some(v)), Err(e) => c.fail(e) }
    });
    reload();
    let files_url = move |id: Id| format!("{}/admin/improvements/{id}/files", c.base_url());
    // Ctrl+V com imagem em qualquer ponto da janela: vai para o pedido em edição ou para o novo pedido
    let paste = window_event_listener(leptos::ev::paste, move |e| {
        if e.default_prevented() { return } // o campo de texto já tratou
        let ev = JsValue::from(e);
        let id = edit_id.get_untracked();
        if id != 0 {
            if grab_clip(&ev) > 0 {
                spawn_local(async move {
                    let r = post_grabbed(&files_url(id), &c.tok()).await.as_string().unwrap_or_default();
                    if r.is_empty() { reload() } else { c.fail(r) }
                });
            }
        } else if paste_pending(&ev) {
            pend.set(pend_vec(pend_list()))
        }
    });
    on_cleanup(move || paste.remove());
    let send = move || {
        let b = body.get_untracked().trim().to_string();
        if (b.is_empty() && pend.get_untracked().is_empty()) || busy.get_untracked() { return }
        let a = area.get_untracked().trim().to_string();
        let req = ImprovementReq { body: b, kind: kind.get_untracked(), area: (!a.is_empty()).then_some(a) };
        busy.set(true);
        spawn_local(async move {
            match c.api().add_improvement(&req).await {
                Ok(it) => {
                    body.set(String::new());
                    let e = upload_pending(&files_url(it.id), &c.tok()).await.as_string().unwrap_or_default();
                    if !e.is_empty() { c.fail(e) }
                    pend.set(vec![]);
                    reload();
                }
                Err(e) => c.fail(e),
            }
            busy.set(false);
        });
    };
    let start_edit = move |it: &Improvement| {
        e_body.set(it.body.clone());
        e_kind.set(it.kind.clone());
        e_area.set(it.area.clone().unwrap_or_default());
        edit_id.set(it.id);
    };
    let save_edit = move || {
        let id = edit_id.get_untracked();
        let req = ImprovementUpdateReq { body: Some(e_body.get_untracked().trim().to_string()), kind: Some(e_kind.get_untracked()), area: Some(e_area.get_untracked().trim().to_string()) };
        busy.set(true);
        spawn_local(async move {
            match c.api().update_improvement(id, &req).await { Ok(_) => { edit_id.set(0); reload() } Err(e) => c.fail(e) }
            busy.set(false);
        });
    };
    let items = move || data.get().map(|d| d.items).unwrap_or_default();
    let open_items = move || { let mut v: Vec<Improvement> = items().into_iter().filter(|i| i.batch.is_none()).collect(); v.sort_by_key(|i| std::cmp::Reverse((i.created_at, i.id))); v };
    let batches = move || {
        let mut out: Vec<(i32, Vec<Improvement>)> = vec![];
        for i in items().into_iter().filter(|i| i.batch.is_some()) {
            let b = i.batch.unwrap_or(0);
            match out.iter_mut().find(|x| x.0 == b) { Some(x) => x.1.push(i), None => out.push((b, vec![i])) }
        }
        for b in out.iter_mut() { b.1.sort_by_key(|i| (i.created_at, i.id)) }
        out.sort_by_key(|x| -x.0); // o mais novo em cima
        out
    };
    let me = move || c.user.get().map(|u| u.username).unwrap_or_default();

    let card = move |it: Improvement| {
        let id = it.id;
        let closed = it.batch.is_some();
        let (it2, it3) = (it.clone(), it.clone());
        let editing = move || edit_id.get() == id;
        let sub = { let mut v = vec![]; if let Some(a) = it.area.clone().filter(|a| !a.is_empty()) { v.push(a) } v.push(format!("{} {}", day_name(it.created_at as f64).to_lowercase(), hm(it.created_at as f64, !c.look.get_untracked().hour12))); v.join(" · ") };
        view! {
            <div class="bx">
                <Show when=move || !editing() fallback={
                    let files = it3.files.clone();
                    move || {
                        let fid = format!("imp-edit-{id}");
                        let files = files.clone();
                        view! {
                            <Kind v=e_kind />
                            <div class="lbr"><label class="lb" for=fid.clone()>"Texto do pedido"</label><FmtBar target=fid.clone() /></div>
                            <textarea id=fid.clone() class="ta" rows="4" placeholder="Texto do pedido" prop:value=move || e_body.get() on:input=move |e| e_body.set(event_target_value(&e))
                                on:keydown={ let f = fid.clone(); move |e| fmt_key(&e, &f) }
                                on:paste=move |e: leptos::ev::ClipboardEvent| { if grab_clip(&JsValue::from(e)) > 0 { spawn_local(async move {
                                    let r = post_grabbed(&files_url(id), &c.tok()).await.as_string().unwrap_or_default();
                                    if r.is_empty() { reload() } else { c.fail(r) }
                                }) } }></textarea>
                            <span class="lb">"Área (opcional)"</span>
                            <div class="fld"><input placeholder="Ex.: Chat, Call, Perfil" prop:value=move || e_area.get() on:input=move |e| e_area.set(event_target_value(&e)) /></div>
                            {(!files.is_empty()).then(|| view! {
                                <div class="istrip">{files.into_iter().map(|f| { let fid = f.id; view! {
                                    <Thumb c=c f=f zoom=zoom remove=Callback::new(move |_| spawn_local(async move { match c.api().delete_improvement_file(id, fid).await { Ok(_) => reload(), Err(e) => c.fail(e) } })) />
                                } }).collect_view()}</div>
                            })}
                            <div class="row iact">
                                <button type="button" class="sbt" on:click=move |_| spawn_local(async move {
                                    let r = pick_and_post(&files_url(id), &c.tok()).await.as_string().unwrap_or_default();
                                    match r.as_str() { "cancel" => {} "" => reload(), e => c.fail(e.to_string()) }
                                })><I n="image-add" class="xs" />"Adicionar print"</button>
                                <span class="f1"></span>
                                <button type="button" class="sbt pl" on:click=move |_| edit_id.set(0)>"Cancelar"</button>
                                <button type="button" class="sbt y" disabled=move || busy.get() on:click=move |_| save_edit()>"Salvar"</button>
                            </div>
                        }
                    }
                }>
                    <div class="itop">{tags(&it.kind)}<small class="mute">{sub.clone()}</small></div>
                    {(!it.body.is_empty()).then(|| view! { <div class="itext">{crate::rich::view(&it.body, &me())}</div> })}
                    {(!it.files.is_empty() || it.removed_prints > 0).then(|| view! {
                        <div class="istrip">{it.files.clone().into_iter().map(|f| view! { <Thumb c=c f=f zoom=zoom /> }).collect_view()}
                            {(0..it.removed_prints.min(4)).map(|_| view! { <div class="imiss">"Print removido"</div> }).collect_view()}</div>
                    })}
                    <div class="row iact end">
                        {closed.then(|| view! { <button type="button" class="sbt" on:click=move |_| spawn_local(async move { match c.api().reopen_improvement(id).await { Ok(_) => reload(), Err(e) => c.fail(e) } })>"Reabrir"</button> })}
                        <button type="button" class="sbt" on:click={ let b = it2.body.clone(); move |_| { copy_text(&b); c.info("Texto copiado.".to_string()) } }><I n="copy" class="xs" />"Copiar"</button>
                        <button type="button" class="sbt" on:click={ let it = it2.clone(); move |_| start_edit(&it) }><I n="pencil" class="xs" />"Editar"</button>
                        <button type="button" class="sbt r" on:click=move |_| ask.set(id)><I n="trash" class="xs" />"Excluir"</button>
                    </div>
                </Show>
            </div>
        }
    };
    let n_open = move || data.with(|d| d.as_ref().map(|d| d.items.iter().filter(|i| i.batch.is_none()).count()).unwrap_or(0));
    let n_done = move || data.with(|d| d.as_ref().map(|d| d.items.iter().filter(|i| i.batch.is_some()).count()).unwrap_or(0));

    view! {
        <div class="wc">
            <Seg opts=Signal::derive(move || vec![format!("Abertos ({})", n_open()), format!("Aplicados ({})", n_done())]) v=tab on=Callback::new(move |i| tab.set(i)) />
            <div class="mlg" class:one=move || tab.get() == 1>
                <div class="bx" style=move || if tab.get() == 1 { "display:none" } else { "" }><h4>"Novo pedido"</h4><div class="c">
                    <Kind v=kind />
                    <div class="lbr"><label class="lb" for="imp-new">"Texto do pedido"</label><FmtBar target="imp-new" /></div>
                    <textarea id="imp-new" class="ta" rows="3" placeholder="O que melhorar no Novinho?" prop:value=move || body.get()
                        on:input=move |e| body.set(event_target_value(&e))
                        on:keydown=move |e| if e.key() == "Enter" && !e.shift_key() && wide() { e.prevent_default(); send() } else { fmt_key(&e, "imp-new") }
                        on:paste=move |e: leptos::ev::ClipboardEvent| { let ev = JsValue::from(e); if paste_pending(&ev) { pend.set(pend_vec(pend_list())) } }></textarea>
                    {move || (!pend.get().is_empty()).then(|| view! {
                        <div class="istrip">{pend.get().into_iter().map(|(pid, url)| { let u = url.clone(); view! {
                            <div class="ithumb"><button type="button" class="ith" on:click=move |_| zoom.set(u.clone()) aria-label="Ampliar print"><img src=url alt="" /></button>
                                <button type="button" class="ix" on:click=move |_| { drop_pending(pid); pend.set(pend_vec(pend_list())) } aria-label="Tirar print"><I n="close" class="xs" /></button></div>
                        } }).collect_view()}</div>
                    })}
                    <label class="lb" for="imp-area">"Área (opcional)"</label>
                    <div class="fld"><input id="imp-area" placeholder="Ex.: Chat, Call, Perfil" prop:value=move || area.get() on:input=move |e| area.set(event_target_value(&e)) /></div>
                    <div class="row iact">
                        <button type="button" class="sbt" on:click=move |_| spawn_local(async move { pend.set(pend_vec(pick_pending().await)) })><I n="image-add" class="xs" />"Adicionar print"</button><span class="f1"></span>
                        <button type="button" class="sbt y" disabled=move || busy.get() on:click=move |_| send()><I n="send" class="xs" />{move || if busy.get() { "Enviando…" } else { "Enviar" }}</button>
                    </div>
                </div></div>
                <div class="pcol">
                    {move || if tab.get() == 0 { open_items().into_iter().map(card).collect_view().into_any() } else {
                        batches().into_iter().map(|(b, its)| { let n = its.len(); view! {
                            <div class="day"><span>{format!("Lote {b} · {n} {}", if n == 1 { "pedido" } else { "pedidos" })}</span></div>
                            {its.into_iter().map(card).collect_view()}
                        } }).collect_view().into_any()
                    }}
                    {move || (data.get().is_some() && if tab.get() == 0 { n_open() == 0 } else { n_done() == 0 }).then(|| view! {
                        <p class="hb">{if tab.get() == 0 { "Nenhum pedido aberto. Dá para colar prints com Ctrl+V." } else { "Nenhum pedido aplicado ainda." }}</p>
                    })}
                </div>
            </div>
            <p class="hb">"Aqui você manda e edita pedidos. Aplicar continua sendo só no app de PC."</p>
        </div>
        {move || (!zoom.get().is_empty()).then(|| view! {
            <div class="mshade izoom" on:click=move |_| zoom.set(String::new())><img src=zoom.get() alt="Print" /></div>
        })}
        {move || (ask.get() != 0).then(|| { let id = ask.get(); view! {
            <crate::admin::Ask title="Excluir pedido" text="O pedido e os prints dele somem. Não dá para desfazer." yes="Excluir" on=Callback::new(move |y: bool| {
                ask.set(0);
                if y { spawn_local(async move { match c.api().delete_improvement(id).await { Ok(_) => reload(), Err(e) => c.fail(e) } }) }
            }) />
        } })}
    }
}
