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
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = pasteAndPost)]
    async fn paste_and_post(ev: &JsValue, url: &str, token: &str) -> JsValue;
}

const KINDS: [(&str, &str); 3] = [("bug", "Bug"), ("melhoria", "Melhoria"), ("urgente", "Urgente")];
fn kind_label(k: &str) -> &'static str {
    KINDS.iter().find(|x| x.0 == k).map(|x| x.1).unwrap_or("Melhoria")
}

/// Lista de prints ainda não enviados (id, endereço local da imagem).
fn pend_vec(v: JsValue) -> Vec<(u32, String)> {
    serde_json::from_str(&v.as_string().unwrap_or_default()).unwrap_or_default()
}

/// O texto copiado para pedir as mudanças (mesmo modelo padrão do app de PC).
fn lote_text(items: &[Improvement], batch: i32) -> String {
    let mut out = format!(
        "Aplique no Novinho (este projeto) o lote {batch} de melhorias que anotei na aba Melhorias do painel admin.\n\nOs textos completos estão abaixo. Se existirem prints, eles não foram gravados na pasta do projeto (confira o destino na aba Melhorias).\n\n{} pedido(s) no lote:\n\n",
        items.len()
    );
    for (i, it) in items.iter().enumerate() {
        let body = it.body.split_whitespace().collect::<Vec<_>>().join(" ");
        let body = if body.is_empty() { "(só print)".to_string() } else { body };
        let prints = match it.files.len() {
            0 => String::new(),
            1 => " (1 print)".to_string(),
            n => format!(" ({n} prints)"),
        };
        out.push_str(&format!("{}. [{}] {}{}\n", i + 1, kind_label(&it.kind), body, prints));
    }
    out.push_str("\nComo trabalhar:\n- ANTES de começar qualquer coisa, rode `git pull` para garantir que o código local está igual ao do GitHub (se houver mudanças não salvas, use `git pull --rebase --autostash`).\n- Siga as convenções do projeto (migrations só aditivas, testes, versão).\n- Faça um pedido por vez. Se algum estiver ambíguo, escolha a opção mais simples e me avise.\n- No fim, diga por número o que foi feito e o que ficou de fora.");
    out
}

/// Ctrl+B, Ctrl+I e Ctrl+U formatam o texto escolhido.
fn fmt_key(e: &leptos::ev::KeyboardEvent, id: &str) {
    if !(e.ctrl_key() || e.meta_key()) { return }
    let m = match e.key().to_lowercase().as_str() { "b" => "**", "i" => "*", "u" => "__", _ => return };
    e.prevent_default();
    wrap_sel(id, m);
}

#[component]
fn Thumb(c: Ctx, f: ImprovementFile, #[prop(optional)] small: bool, zoom: RwSignal<String>, #[prop(optional)] remove: Option<Callback<()>>) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let (tok, base, id) = (c.tok(), c.base_url(), f.id);
    spawn_local(async move {
        if let Ok(v) = blob_url5(&format!("{base}/admin/improvement-files/{id}"), &tok, 0).await {
            let _ = url.try_set(v.as_string().unwrap_or_default());
        }
    });
    view! {
        <div class="ithumb" class:sm=small>
            <button class="ith" on:click=move |_| zoom.set(url.get_untracked()) aria-label="Ampliar print">
                <Show when=move || !url.get().is_empty() fallback=|| view! { <span class="ph">"…"</span> }><img src=move || url.get() alt="" /></Show>
            </button>
            {remove.map(|r| view! { <button class="ix" on:click=move |_| r.run(()) aria-label="Tirar print"><I n="close" class="xs" /></button> })}
        </div>
    }
}

#[component]
fn Chips(v: RwSignal<String>) -> impl IntoView {
    view! {
        <div class="kchips">
            {KINDS.into_iter().map(|(k, l)| view! {
                <button type="button" class=format!("kchip k-{k}") class:on=move || v.get() == k on:click=move |_| v.set(k.to_string())>{l}</button>
            }).collect_view()}
        </div>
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
    let expanded = RwSignal::new(Vec::<i32>::new());
    let zoom = RwSignal::new(String::new());
    // edição de um pedido já enviado
    let edit_id = RwSignal::new(0 as Id);
    let e_body = RwSignal::new(String::new());
    let e_kind = RwSignal::new(String::new());
    let e_area = RwSignal::new(String::new());
    // confirmações: (título, texto, botão, ação: 0 apagar pedido / 1 marcar lote como aplicado, id)
    let ask = RwSignal::new(None::<(&'static str, String, &'static str, u8, Id)>);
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
            spawn_local(async move {
                let r = paste_and_post(&ev, &files_url(id), &c.tok()).await.as_string().unwrap_or_default();
                match r.as_str() { "none" => {} "" => reload(), e => c.fail(e.to_string()) }
            });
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
    let run = move |a: u8, id: Id| {
        ask.set(None);
        spawn_local(async move {
            match a {
                0 => match c.api().delete_improvement(id).await { Ok(_) => reload(), Err(e) => c.fail(e) },
                _ => match c.api().close_improvements().await { Ok(r) => { c.fail(format!("Lote {} marcado como aplicado ({} pedido(s)).", r.batch, r.count)); reload() } Err(e) => c.fail(e) },
            }
        });
    };
    let items = move || data.get().map(|d| d.items).unwrap_or_default();
    let open_items = move || { let mut v: Vec<Improvement> = items().into_iter().filter(|i| i.batch.is_none()).collect(); v.sort_by_key(|i| (i.created_at, i.id)); v };
    let next_batch = move || data.get().map(|d| d.next_batch).unwrap_or(1);
    let batches = move || {
        let mut out: Vec<(i32, Vec<Improvement>)> = vec![];
        for i in items().into_iter().filter(|i| i.batch.is_some()) {
            let b = i.batch.unwrap_or(0);
            match out.iter_mut().find(|x| x.0 == b) { Some(x) => x.1.push(i), None => out.push((b, vec![i])) }
        }
        for b in out.iter_mut() { b.1.sort_by_key(|i| (i.created_at, i.id)) }
        out.sort_by_key(|x| x.0);
        out
    };
    let me = move || c.user.get().map(|u| u.username).unwrap_or_default();

    let bubble = move |it: Improvement| {
        let id = it.id;
        let closed = it.batch.is_some();
        let it2 = it.clone();
        let it3 = it.clone();
        let editing = move || edit_id.get() == id;
        view! {
            <div class="ibub-w" class:muted=closed>
                <div class="ibub">
                    <Show when=move || !editing() fallback={
                        let files = it3.files.clone();
                        move || {
                            let fid = format!("imp-edit-{id}");
                            let files = files.clone();
                            view! {
                                <textarea id=fid.clone() class="iarea" rows="4" placeholder="Texto do pedido" prop:value=move || e_body.get() on:input=move |e| e_body.set(event_target_value(&e))
                                    on:keydown={ let f = fid.clone(); move |e| fmt_key(&e, &f) }
                                    on:paste=move |e: leptos::ev::ClipboardEvent| { let ev = JsValue::from(e); spawn_local(async move {
                                        let r = paste_and_post(&ev, &files_url(id), &c.tok()).await.as_string().unwrap_or_default();
                                        match r.as_str() { "none" => {} "" => reload(), e => c.fail(e.to_string()) }
                                    }) }></textarea>
                                <div class="irow"><Chips v=e_kind /><span class="grow"></span><FmtBar target=fid /></div>
                                <input class="ifield" placeholder="Área (opcional)" prop:value=move || e_area.get() on:input=move |e| e_area.set(event_target_value(&e)) />
                                {(!files.is_empty()).then(|| view! {
                                    <div class="istrip">{files.into_iter().map(|f| { let fid = f.id; view! {
                                        <Thumb c=c f=f small=true zoom=zoom remove=Callback::new(move |_| spawn_local(async move { match c.api().delete_improvement_file(id, fid).await { Ok(_) => reload(), Err(e) => c.fail(e) } })) />
                                    } }).collect_view()}</div>
                                })}
                                <div class="irow">
                                    <button class="ibtn" on:click=move |_| spawn_local(async move {
                                        let r = pick_and_post(&files_url(id), &c.tok()).await.as_string().unwrap_or_default();
                                        match r.as_str() { "cancel" => {} "" => reload(), e => c.fail(e.to_string()) }
                                    })><I n="image-add" class="sm" />"Adicionar print"</button>
                                    <span class="grow"></span>
                                    <button class="ibtn" on:click=move |_| edit_id.set(0)>"Cancelar"</button>
                                    <button class="ibtn pri" disabled=move || busy.get() on:click=move |_| save_edit()>"Salvar"</button>
                                </div>
                            }
                        }
                    }>
                        {(!it.files.is_empty()).then(|| { let one = it.files.len() == 1; view! {
                            <div class="istrip" class:one=one>{it.files.clone().into_iter().map(|f| view! { <Thumb c=c f=f zoom=zoom /> }).collect_view()}</div>
                        } })}
                        {(it.removed_prints > 0).then(|| view! {
                            <div class="istrip">{(0..it.removed_prints.min(4)).map(|_| view! { <div class="imiss">"Print removido"</div> }).collect_view()}</div>
                        })}
                        {(!it.body.is_empty()).then(|| view! { <div class="itext">{crate::rich::view(&it.body, &me())}</div> })}
                        <div class="imeta">
                            <span class=format!("kchip on k-{}", it.kind)>{kind_label(&it.kind)}</span>
                            {it.area.clone().filter(|a| !a.is_empty()).map(|a| view! { <span class="iar">{a}</span> })}
                            <span class="mute">{hm(it.created_at as f64, true)}</span>
                        </div>
                    </Show>
                </div>
                <Show when=move || !editing()>
                    <div class="iacts">
                        {closed.then(|| view! { <button class="ibtn" on:click=move |_| spawn_local(async move { match c.api().reopen_improvement(id).await { Ok(_) => reload(), Err(e) => c.fail(e) } })>"Reabrir"</button> })}
                        <button class="ibtn" on:click={ let b = it2.body.clone(); move |_| { copy_text(&b); c.fail("Texto copiado.".to_string()) } }>"Copiar"</button>
                        <button class="ibtn" on:click={ let it = it2.clone(); move |_| start_edit(&it) }><I n="pencil" class="sm" />"Editar"</button>
                        <button class="ibtn red" on:click=move |_| ask.set(Some(("Excluir pedido", "O pedido e os prints dele somem. Não dá para desfazer.".to_string(), "Excluir", 0, id)))><I n="trash" class="sm" />"Excluir"</button>
                    </div>
                </Show>
            </div>
        }
    };

    // dia de cada pedido (separador), como na conversa do app de PC
    let with_days = move |v: Vec<Improvement>| {
        let mut last = String::new();
        v.into_iter().map(|it| {
            let d = date(it.created_at as f64);
            let sep = (d != last).then(|| { last = d.clone(); view! { <div class="iday"><span>{d}</span></div> } });
            view! { {sep}{bubble(it)} }
        }).collect_view()
    };

    view! {
        <div class="improve">
            <div class="ihead">
                <h2><I n="bulb" class="acc" />"Melhorias Internas"</h2>
                <p class="mute">"Anote o que melhorar no Novinho, com prints. Quando juntar o suficiente, copie o lote e peça tudo de uma vez."</p>
                <div class="irow">
                    <button class="ibtn pri" disabled=move || open_items().is_empty() on:click=move |_| { copy_text(&lote_text(&open_items(), next_batch())); c.fail("Lote copiado.".to_string()) }>
                        <I n="copy" class="sm" />{move || format!("Copiar lote ({})", open_items().len())}</button>
                </div>
                <p class="hint">"Enviar direto para o projeto e escolher a pasta de destino ficam no app de PC."</p>
            </div>
            <div class="ifeed">
                {move || batches().into_iter().map(|(b, its)| {
                    let n = its.len();
                    let open = move || expanded.get().contains(&b);
                    view! {
                        <button class="ilote" on:click=move |_| expanded.update(|v| if let Some(i) = v.iter().position(|x| *x == b) { v.remove(i); } else { v.push(b) })>
                            <span class="okdot"><I n="check" class="xs" /></span>
                            <b>{format!("Lote {b} aplicado · {n} pedido(s)")}</b>
                            <I n=if open() { "angle-small-up" } else { "angle-small-down" } class="sm mute" />
                        </button>
                        {open().then(|| with_days(its.clone()))}
                    }
                }).collect_view()}
                {move || (!open_items().is_empty()).then(|| view! {
                    <div class="ibar"><i></i><b>{format!("LOTE {}", next_batch())}</b>
                        <button class="ibtn" disabled=move || busy.get() on:click=move |_| ask.set(Some(("Marcar como aplicado", format!("O lote {} fecha e os prints dele são apagados para liberar espaço. Os textos continuam guardados.", next_batch()), "Marcar como aplicado", 1, 0)))><I n="check" class="sm" />"Marcar como aplicado"</button><i></i></div>
                })}
                {move || with_days(open_items())}
                {move || (open_items().is_empty() && data.get().is_some()).then(|| view! {
                    <div class="iempty"><b>{format!("Nenhum pedido no lote {}", next_batch())}</b><span class="mute">"Escreva a primeira melhoria abaixo. Cole prints com Ctrl+V."</span></div>
                })}
            </div>
            <div class="icomp">
                {move || (!pend.get().is_empty()).then(|| view! {
                    <div class="istrip">{pend.get().into_iter().map(|(pid, url)| { let u = url.clone(); view! {
                        <div class="ithumb sm"><button class="ith" on:click=move |_| zoom.set(u.clone())><img src=url alt="" /></button>
                            <button class="ix" on:click=move |_| { drop_pending(pid); pend.set(pend_vec(pend_list())) } aria-label="Tirar print"><I n="close" class="xs" /></button></div>
                    } }).collect_view()}</div>
                })}
                <textarea id="imp-new" class="iarea" rows="3" placeholder="O que melhorar no Novinho? Cole um print com Ctrl+V." prop:value=move || body.get()
                    on:input=move |e| body.set(event_target_value(&e))
                    on:keydown=move |e| if e.key() == "Enter" && !e.shift_key() { e.prevent_default(); send() } else { fmt_key(&e, "imp-new") }
                    on:paste=move |e: leptos::ev::ClipboardEvent| { let ev = JsValue::from(e); if paste_pending(&ev) { pend.set(pend_vec(pend_list())) } }></textarea>
                <div class="irow"><Chips v=kind /><span class="grow"></span><FmtBar target="imp-new" /></div>
                <div class="irow">
                    <input class="ifield grow" placeholder="Área (opcional)" prop:value=move || area.get() on:input=move |e| area.set(event_target_value(&e)) />
                    <button class="ibtn" on:click=move |_| spawn_local(async move { pend.set(pend_vec(pick_pending().await)) })><I n="image-add" class="sm" />"Print"</button>
                    <button class="ibtn pri" disabled=move || busy.get() on:click=move |_| send()><I n="send" class="sm" />"Enviar"</button>
                </div>
                <p class="hint">"Enter envia · Shift+Enter quebra a linha · Ctrl+V cola print · Ctrl+B negrito, Ctrl+I itálico, Ctrl+U sublinhado"</p>
            </div>
            {move || (!zoom.get().is_empty()).then(|| view! {
                <div class="mshade izoom" on:click=move |_| zoom.set(String::new())><img src=zoom.get() alt="Print" /></div>
            })}
            {move || ask.get().map(|(t, txt, b, a, id)| view! {
                <div class="mshade" on:click=move |_| ask.set(None)>
                    <div class="modal confirm" on:click=|e| e.stop_propagation()>
                        <h3>{t}</h3><p>{txt}</p>
                        <div class="ufoot"><button class="btn alt" on:click=move |_| ask.set(None)>"Cancelar"</button><button class=if a == 0 { "btn red" } else { "btn" } on:click=move |_| run(a, id)>{b}</button></div>
                    </div>
                </div>
            })}
        </div>
    }
}
