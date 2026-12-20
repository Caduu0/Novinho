//! Início (fotos + canais), conversa em balões e a lista "Nova conversa".
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use gloo_timers::future::TimeoutFuture;
use wasm_bindgen::prelude::*;

use crate::state::*;
use crate::ui::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    async fn blob_url2(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
}

#[component]
pub fn HomeShell(c: Ctx) -> impl IntoView {
    view! {
        <div class="screen wide" style="max-width:none">
            <div class="home" class:in-chat=move || c.screen.get() == Screen::Chat>
                <Rail c=c />
                <Channels c=c />
                <div class="pane">
                    <Show when=move || c.cur.get().is_some() fallback=move || view! { <div class="empty" style="display:grid">"Escolha uma conversa"</div> }>
                        <Chat c=c />
                    </Show>
                </div>
            </div>
            <Show when=move || c.sheet.get()><NewChat c=c /></Show>
        </div>
    }
}

/// Faixa da esquerda: foto do servidor no topo (sem texto), depois as DMs (mais recente primeiro) e o "+".
#[component]
fn Rail(c: Ctx) -> impl IntoView {
    view! {
        <nav class="rail">
            <button class="item" class:sel=move || c.cur_dm.get().is_none() on:click=move |_| back_to_server(c) aria-label="Servidor"><GuildIcon c=c size=48 /></button>
            <For each=move || c.dms.get().items key=|d| (d.user.id, d.pinned, d.channel_id) children=move |d| {
                let u = d.user.clone();
                let u2 = u.clone();
                let pinned = d.pinned;
                let id = u.id;
                view! {
                    <button class="item" class:sel=move || c.cur_dm.get().is_some_and(|x| x.id == id) on:click=move |_| open_dm_with(c, u2.clone()) aria-label=u.display_name.clone()>
                        <Av c=c id=u.id name=u.display_name.clone() size=48 status=true />
                        {pinned.then(|| view! { <span class="pin">"📌"</span> })}
                        <Show when=move || d.channel_id.is_some_and(|cid| c.unread.get().contains(&cid))><span class="dot" style="position:absolute;right:-2px;top:-2px"></span></Show>
                    </button>
                }
            } />
            <button class="plus" on:click=move |_| c.sheet.set(true) aria-label="Nova conversa">"+"</button>
        </nav>
    }
}

fn chan_row(c: Ctx, ch: Channel) -> impl IntoView {
    let id = ch.id;
    let voice = ch.kind == ChannelKind::Voice;
    let open = ch.clone();
    let name = ch.name.clone();
    view! {
        <button class="ch" class:sel=move || c.cur.get().is_some_and(|x| x.id == id) on:click=move |_| {
            if voice { crate::call::enter(c, id, open.name.clone()) } else { open_channel(c, open.clone(), format!("# {}", open.name), None) }
        }>
            <span>{if voice { "🔊" } else { "#" }}</span><b>{name}</b>
            {ch.restricted.then(|| view! { <span class="mute">"🔒"</span> })}
            {(!voice).then(|| view! { <Show when=move || c.unread.get().contains(&id)><span class="badge">"•"</span></Show> })}
            {voice.then(|| move || { let n = c.vstates.get().iter().filter(|s| s.channel_id == id).count(); (n > 0).then(|| view! { <span class="live">"● "{n}</span> }) })}
        </button>
    }
}

#[component]
fn Channels(c: Ctx) -> impl IntoView {
    let loose = move |kind: ChannelKind| c.channels.get().into_iter().filter(|x| x.kind == kind && x.category_id.is_none() && !x.name.starts_with("dm-")).collect::<Vec<_>>();
    let cats = move || {
        let mut k = c.cats.get();
        k.sort_by_key(|x| (x.position, x.id));
        k.into_iter()
            .map(|k| {
                let list = c.channels.get().into_iter().filter(|x| x.category_id == Some(k.id) && !x.name.starts_with("dm-")).collect::<Vec<_>>();
                (k, list)
            })
            .filter(|(_, l)| !l.is_empty())
            .collect::<Vec<_>>()
    };
    let me = move || c.user.get();
    view! {
        <section class="chans">
            <header>{move || c.guild.get().map(|g| g.name).unwrap_or_default()}" ▾"</header>
            <div class="list">
                <Show when=move || !loose(ChannelKind::Text).is_empty()><div class="sec">"TEXTO"</div></Show>
                <For each=move || loose(ChannelKind::Text) key=|ch| (ch.id, ch.name.clone(), ch.restricted) children=move |ch| chan_row(c, ch) />
                <Show when=move || !loose(ChannelKind::Voice).is_empty()><div class="sec">"VOZ"</div></Show>
                <For each=move || loose(ChannelKind::Voice) key=|ch| (ch.id, ch.name.clone(), ch.restricted) children=move |ch| chan_row(c, ch) />
                <For each=cats key=|(k, l)| (k.id, k.name.clone(), l.iter().map(|x| (x.id, x.name.clone())).collect::<Vec<_>>()) children=move |(k, l)| view! {
                    <div class="sec">{k.name.to_uppercase()}</div>
                    {l.into_iter().map(|ch| chan_row(c, ch)).collect_view()}
                } />
            </div>
            {move || me().map(|u| {
                let uid = u.id;
                let nm = u.display_name.clone();
                view! {
                    <div class="me">
                        <button on:click=move |_| c.screen.set(Screen::Profile) aria-label="Meu perfil"><Av c=c id=uid name=nm.clone() size=40 status=true /></button>
                        <button class="who" on:click=move |_| c.screen.set(Screen::Profile)><b>{nm.clone()}</b><small>"online"</small></button>
                        <button class="ib" on:click=move |_| c.screen.set(Screen::Settings) aria-label="Configurações">"⚙️"</button>
                    </div>
                }
            })}
        </section>
    }
}

#[component]
fn AttImg(c: Ctx, id: Id) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let (tok, base) = (c.tok(), c.base_url());
    spawn_local(async move {
        if let Ok(v) = blob_url2(&format!("{base}/attachments/{id}"), &tok, 0).await {
            url.set(v.as_string().unwrap_or_default());
        }
    });
    view! { <Show when=move || !url.get().is_empty()><img src=move || url.get() style="max-width:100%;border-radius:10px;margin-top:4px;display:block" alt="" /></Show> }
}

#[component]
fn FileChip(c: Ctx, a: Attachment) -> impl IntoView {
    let (id, name) = (a.id, a.name.clone());
    let size = if a.size > 1_000_000 { format!("{:.1} MB", a.size as f64 / 1e6) } else { format!("{} KB", (a.size / 1000).max(1)) };
    view! {
        <button class="file" on:click=move |_| { let (u, t, n) = (format!("{}/attachments/{id}", c.base_url()), c.tok(), name.clone()); spawn_local(async move { let _ = download(&u, &t, &n).await; }) }>
            <span>"📎"</span><b>{a.name.clone()}</b><small>{size}</small></button>
    }
}

#[component]
fn Bubble(c: Ctx, m: Message) -> impl IntoView {
    let me = c.user.get_untracked();
    let my_id = me.as_ref().map(|u| u.id).unwrap_or(0);
    let my_name = me.map(|u| u.username).unwrap_or_default();
    let mine = m.author.id == my_id;
    let color = if mine { "inherit".to_string() } else { member_name_color(c, m.author.id) };
    let is_dm = c.cur_dm.get_untracked().is_some();
    let h24 = c.th_h24.get_untracked();
    let atts: Vec<Attachment> = if m.attachments.is_empty() { m.attachment.clone().into_iter().collect() } else { m.attachments.clone() };
    let (cid, mid) = (m.channel_id, m.id);
    let rx: Vec<(String, usize, bool)> = m.reactions.iter().map(|r| (r.emoji.clone(), r.users.len(), r.users.contains(&my_id))).collect();
    // toque longo (celular), botão direito e "⋯" (computador) abrem o menu
    let gen = RwSignal::new(0u32);
    let (m1, m2) = (m.clone(), m.clone());
    let down = move |_| {
        gen.update(|g| *g += 1);
        let my = gen.get_untracked();
        let m = m1.clone();
        spawn_local(async move {
            TimeoutFuture::new(450).await;
            if gen.try_get_untracked() == Some(my) {
                c.menu.set(Some(m));
            }
        });
    };
    let cancel = move |_| { gen.try_update(|g| *g += 1); };
    let quote = m.reply_to.clone().map(|r| view! { <div class="quote"><b>{r.author_name.clone()}</b><span>{r.snippet.replace("**", "").replace("__", "").replace('*', "")}</span></div> });
    view! {
        <div class="row" class:mine=mine id=format!("m-{mid}")>
            {(!mine).then(|| view! { <Av c=c id=m.author.id name=m.author.display_name.clone() size=32 /> })}
            <div class="bub" on:touchstart=down on:touchend=cancel on:touchmove=cancel on:touchcancel=cancel
                on:contextmenu=move |e| { e.prevent_default(); c.menu.set(Some(m2.clone())) }>
                <button class="more" aria-label="Ações" on:click={let m3 = m.clone(); move |_| c.menu.set(Some(m3.clone()))}>"⋯"</button>
                {(!mine && !is_dm).then(|| view! { <span class="nm" style=format!("color:{color}")>{m.author.display_name.clone()}</span> })}
                {quote}
                {m.pinned.then(|| view! { <span class="pin">"📌 "</span> })}
                {crate::rich::view(&m.content, &my_name)}
                {atts.into_iter().filter(|a| !a.removed).map(|a| if a.image { view! { <AttImg c=c id=a.id /> }.into_any() } else { view! { <FileChip c=c a=a /> }.into_any() }).collect_view()}
                <span class="tm">{hm(m.created_at as f64, h24)}{if m.edited { " · editada" } else { "" }}</span>
                <div>{rx.into_iter().map(|(e, n, on)| { let e2 = e.clone(); view! {
                    <button class="rx" class:on=on on:click=move |_| { let e = e2.clone(); spawn_local(async move { if let Err(x) = c.api().react(cid, mid, &e).await { c.fail(x) } }) }>{e}" "{n}</button>
                } }).collect_view()}</div>
            </div>
        </div>
    }
}

#[component]
pub fn Chat(c: Ctx) -> impl IntoView {
    let (text, set_text) = signal(String::new());
    let sending = RwSignal::new(false);
    // editar: coloca o texto da mensagem no campo
    Effect::new(move |_| {
        if let Some(m) = c.editing.get() {
            set_text.set(m.content.clone());
            focus("composer");
        }
    });
    let send = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let (t, Some(ch)) = (text.get_untracked(), c.cur.get_untracked()) else { return };
        if t.trim().is_empty() || sending.get_untracked() {
            return;
        }
        let editing = c.editing.get_untracked();
        let reply = c.reply.get_untracked().map(|m| m.id);
        set_text.set(String::new());
        c.editing.set(None);
        c.reply.set(None);
        spawn_local(async move {
            let r = match editing {
                Some(m) => c.api().edit_msg(ch.id, m.id, &t).await,
                None => c.api().send_msg(ch.id, &t, reply).await.map(|_| ()),
            };
            if let Err(e) = r {
                c.fail(e)
            }
        });
    };
    let attach = move |_| {
        let Some(ch) = c.cur.get_untracked() else { return };
        let content = text.get_untracked();
        sending.set(true);
        spawn_local(async move {
            let r = pick_and_send(&c.base_url(), ch.id, &c.tok(), &content).await.as_string().unwrap_or_default();
            sending.set(false);
            if r.is_empty() {
                set_text.set(String::new());
            } else if r != "cancel" {
                c.fail(r);
            }
        });
    };
    let sub = move || match c.cur_dm.get() {
        Some(u) => if c.online.get().contains(&u.id) { "online".to_string() } else { "offline".to_string() },
        None => format!("{} online", c.online.get().len()),
    };
    // sugestões de @menção: pessoas, cargos que aceitam menção e @everyone
    let sugg = move || {
        let t = text.get();
        let at = t.rfind('@')?;
        if t[..at].chars().next_back().is_some_and(|ch| ch.is_alphanumeric()) {
            return None;
        }
        let q = t[at + 1..].to_lowercase();
        if q.contains(char::is_whitespace) {
            return None;
        }
        let mut out: Vec<(String, String)> = vec![];
        if "everyone".starts_with(&q) {
            out.push(("everyone".into(), "Avisar todo mundo".into()));
        }
        for r in c.roles.get().iter().filter(|r| r.mentionable) {
            let k = r.name.to_lowercase().replace(' ', "");
            if k.starts_with(&q) {
                out.push((k, format!("Cargo {}", r.name)));
            }
        }
        for m in c.members.get().iter().filter(|m| !m.disabled) {
            if m.user.username.to_lowercase().starts_with(&q) || m.user.display_name.to_lowercase().starts_with(&q) {
                out.push((m.user.username.clone(), m.user.display_name.clone()));
            }
        }
        out.truncate(6);
        (!out.is_empty()).then_some((at, out))
    };
    let fmt = move |mark: &'static str| move |_: leptos::ev::MouseEvent| wrap_sel("composer", mark);
    view! {
        <div class="top">
            <button class="ib back" on:click=move |_| if c.cur_dm.get_untracked().is_some() { back_to_server(c) } else { c.screen.set(Screen::Home) } aria-label="Voltar">"←"</button>
            {move || c.cur_dm.get().map(|u| view! { <button on:click=move |_| c.card.set(Some(u.id))><Av c=c id=u.id name=u.display_name.clone() size=36 status=true /></button> })}
            <h2>{move || c.cur_title.get()}<small>{sub}</small></h2>
            <button class="ib" on:click=move |_| c.screen.set(Screen::Members) aria-label="Membros">"👥"</button>
        </div>
        <div id="msgs" class="msgs" class:flat=move || !c.th_bubbles.get()>
            <For each=move || c.msgs.get() key=|m| (m.id, m.edited, m.content.clone(), m.pinned, m.reactions.iter().map(|r| format!("{}{:?}", r.emoji, r.users)).collect::<String>()) children=move |m| view! { <Bubble c=c m=m /> } />
        </div>
        {move || sugg().map(|(at, list)| view! {
            <div class="sugg">{list.into_iter().map(|(k, label)| {
                let k2 = k.clone();
                view! { <button type="button" on:pointerdown=|e| e.prevent_default() on:click=move |_| { let t = text.get_untracked(); set_text.set(format!("{}@{} ", &t[..at], k2)); focus("composer") }>
                    <b>"@"{k}</b><small>{label}</small></button> }
            }).collect_view()}</div>
        })}
        {move || c.reply.get().map(|m| view! {
            <div class="ctx-bar"><span>"↩ Respondendo a "<b>{m.author.display_name.clone()}</b></span>
                <button class="ib" on:click=move |_| c.reply.set(None) aria-label="Cancelar">"✕"</button></div>
        })}
        {move || c.editing.get().map(|_| view! {
            <div class="ctx-bar"><span>"✏️ Editando mensagem"</span>
                <button class="ib" on:click=move |_| { c.editing.set(None); set_text.set(String::new()) } aria-label="Cancelar">"✕"</button></div>
        })}
        <form class="compose" on:submit=send>
            <div class="fmt">
                <button type="button" on:pointerdown=|e| e.prevent_default() on:click=fmt("**") aria-label="Negrito"><b>"B"</b></button>
                <button type="button" on:pointerdown=|e| e.prevent_default() on:click=fmt("*") aria-label="Itálico"><i>"I"</i></button>
                <button type="button" on:pointerdown=|e| e.prevent_default() on:click=fmt("__") aria-label="Sublinhado"><u>"U"</u></button>
            </div>
            <div class="row-in">
                <button type="button" class="ib att" on:click=attach aria-label="Anexar" disabled=move || c.editing.get().is_some()>"📎"</button>
                <input id="composer" placeholder=move || format!("Mensagem em {}", c.cur_title.get()) autocomplete="off" enterkeyhint="send" prop:value=move || text.get() on:input=move |e| set_text.set(event_target_value(&e)) />
                <button class="send" type="submit" aria-label="Enviar">"➤"</button>
            </div>
        </form>
        <MsgMenu c=c />
    }
}

/// Menu da mensagem: reagir, responder, editar, fixar, copiar, apagar.
#[component]
fn MsgMenu(c: Ctx) -> impl IntoView {
    view! {
        {move || c.menu.get().map(|m| {
            let me_id = c.user.get_untracked().map(|u| u.id).unwrap_or(0);
            let mine = m.author.id == me_id;
            let is_dm = c.cur_dm.get_untracked().is_some();
            let can_del = mine || c.perm("manage_messages");
            let can_pin = is_dm || c.perm("manage_messages");
            let (cid, mid, pinned) = (m.channel_id, m.id, m.pinned);
            let close = move || c.menu.set(None);
            let run = move |f: std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>>>>| {
                c.menu.set(None);
                spawn_local(async move { if let Err(e) = f.await { c.fail(e) } });
            };
            let (m_reply, m_edit, m_copy) = (m.clone(), m.clone(), m.content.clone());
            view! {
                <div class="shade" on:click=move |_| close()>
                    <div class="sheet" on:click=move |e| e.stop_propagation()>
                        <div class="grab"></div>
                        <div class="emojis">{["👍", "❤️", "😂", "😮", "😢", "🙏"].into_iter().map(|e| view! {
                            <button on:click=move |_| run(Box::pin(async move { c.api().react(cid, mid, e).await }))>{e}</button>
                        }).collect_view()}</div>
                        <button class="li" on:click=move |_| { c.editing.set(None); c.reply.set(Some(m_reply.clone())); c.menu.set(None); focus("composer") }><span class="ic">"↩"</span><b>"Responder"</b></button>
                        {mine.then(|| view! { <button class="li" on:click=move |_| { c.reply.set(None); c.editing.set(Some(m_edit.clone())); c.menu.set(None) }><span class="ic">"✏️"</span><b>"Editar"</b></button> })}
                        {can_pin.then(|| view! { <button class="li" on:click=move |_| run(Box::pin(async move { c.api().pin(cid, mid, !pinned).await }))><span class="ic">"📌"</span><b>{if pinned { "Desafixar" } else { "Fixar" }}</b></button> })}
                        <button class="li" on:click=move |_| { copy_text(&m_copy); c.menu.set(None) }><span class="ic">"📋"</span><b>"Copiar texto"</b></button>
                        {can_del.then(|| view! { <button class="li danger-t" on:click=move |_| run(Box::pin(async move { c.api().delete_msg(cid, mid).await }))><span class="ic">"🗑"</span><b>"Apagar"</b></button> })}
                    </div>
                </div>
            }
        })}
    }
}

/// Lista "Nova conversa": só contas ativas com chat liberado.
#[component]
fn NewChat(c: Ctx) -> impl IntoView {
    let (q, set_q) = signal(String::new());
    let list = move || {
        let q = q.get().to_lowercase();
        c.people.get().into_iter().filter(|p| q.is_empty() || p.user.display_name.to_lowercase().contains(&q) || p.user.username.to_lowercase().contains(&q)).collect::<Vec<_>>()
    };
    view! {
        <div class="shade" on:click=move |_| c.sheet.set(false)>
            <div class="sheet" on:click=move |e| e.stop_propagation()>
                <div class="grab"></div>
                <div style="display:flex;align-items:center"><h2 style="flex:1">"Nova conversa"</h2><button class="ib" on:click=move |_| c.sheet.set(false) aria-label="Fechar">"✕"</button></div>
                <input class="search" placeholder="🔍 Buscar pessoa…" on:input=move |e| set_q.set(event_target_value(&e)) />
                <div class="label">{move || format!("PESSOAS COM CHAT LIBERADO · {}", c.people.get().len())}</div>
                <div class="list">
                    <For each=list key=|p| p.user.id children=move |p| {
                        let u = p.user.clone();
                        let id = u.id;
                        view! {
                            <button class="li" on:click=move |_| open_dm_with(c, u.clone())>
                                <Av c=c id=id name=p.user.display_name.clone() size=44 status=true />
                                <b>{p.user.display_name.clone()}<small>{move || if c.online.get().contains(&id) { "online" } else { "offline" }}</small></b>
                                <span>"💬"</span>
                            </button>
                        }
                    } />
                </div>
                <p class="mute small center" style="margin-top:10px">"Só aparecem contas ativas e com o chat liberado pelo dono."</p>
            </div>
        </div>
    }
}
