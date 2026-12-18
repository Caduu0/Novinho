//! Início (fotos + canais), conversa em balões e a lista "Nova conversa".
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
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
            <div class="item sel"><GuildIcon c=c size=48 /></div>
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

#[component]
fn Channels(c: Ctx) -> impl IntoView {
    let texts = move || c.channels.get().into_iter().filter(|x| x.kind == ChannelKind::Text && !x.name.starts_with("dm-")).collect::<Vec<_>>();
    let voices = move || c.channels.get().into_iter().filter(|x| x.kind == ChannelKind::Voice).collect::<Vec<_>>();
    let me = move || c.user.get();
    view! {
        <section class="chans">
            <header>{move || c.guild.get().map(|g| g.name).unwrap_or_default()}" ▾"</header>
            <div class="list">
                <div class="sec">"TEXTO"</div>
                <For each=texts key=|ch| (ch.id, ch.name.clone()) children=move |ch| {
                    let id = ch.id;
                    let name = ch.name.clone();
                    let open = ch.clone();
                    view! {
                        <button class="ch" class:sel=move || c.cur.get().is_some_and(|x| x.id == id) on:click=move |_| open_channel(c, open.clone(), format!("# {}", open.name), None)>
                            <span>"#"</span><b>{name}</b>
                            <Show when=move || c.unread.get().contains(&id)><span class="badge">"•"</span></Show>
                        </button>
                    }
                } />
                <div class="sec">"VOZ"</div>
                <For each=voices key=|ch| (ch.id, ch.name.clone()) children=move |ch| {
                    let id = ch.id;
                    let name = ch.name.clone();
                    view! {
                        <button class="ch" on:click=move |_| crate::call::enter(c, id, name.clone())>
                            <span>"🔊"</span><b>{ch.name.clone()}</b>
                            {move || { let n = c.vstates.get().iter().filter(|s| s.channel_id == id).count(); (n > 0).then(|| view! { <span class="live">"● "{n}</span> }) }}
                        </button>
                    }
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
fn Bubble(c: Ctx, m: Message) -> impl IntoView {
    let mine = c.user.get_untracked().is_some_and(|u| u.id == m.author.id);
    let color = if mine { "inherit".to_string() } else { member_name_color(c, m.author.id) };
    let is_dm = c.cur_dm.get_untracked().is_some();
    let h24 = c.th_h24.get_untracked();
    let atts: Vec<Attachment> = if m.attachments.is_empty() { m.attachment.clone().into_iter().collect() } else { m.attachments.clone() };
    let rx: Vec<(String, usize)> = m.reactions.iter().map(|r| (r.emoji.clone(), r.users.len())).collect();
    view! {
        <div class="row" class:mine=mine>
            {(!mine).then(|| view! { <Av c=c id=m.author.id name=m.author.display_name.clone() size=32 /> })}
            <div class="bub">
                {(!mine && !is_dm).then(|| view! { <span class="nm" style=format!("color:{color}")>{m.author.display_name.clone()}</span> })}
                {m.content.clone()}
                {atts.into_iter().filter(|a| !a.removed).map(|a| if a.image { view! { <AttImg c=c id=a.id /> }.into_any() } else { view! { <div>"📎 "{a.name}</div> }.into_any() }).collect_view()}
                <span class="tm">{hm(m.created_at as f64, h24)}{if m.edited { " · editada" } else { "" }}</span>
                <div>{rx.into_iter().map(|(e, n)| view! { <span class="rx">{e}" "{n}</span> }).collect_view()}</div>
            </div>
        </div>
    }
}

#[component]
pub fn Chat(c: Ctx) -> impl IntoView {
    let (text, set_text) = signal(String::new());
    let send = move |ev: leptos::ev::SubmitEvent| {
        ev.prevent_default();
        let (t, Some(ch)) = (text.get_untracked(), c.cur.get_untracked()) else { return };
        if t.trim().is_empty() {
            return;
        }
        set_text.set(String::new());
        spawn_local(async move {
            if let Err(e) = c.api().send_msg(ch.id, &t).await {
                c.fail(e)
            }
        });
    };
    let sub = move || match c.cur_dm.get() {
        Some(u) => if c.online.get().contains(&u.id) { "online".to_string() } else { "offline".to_string() },
        None => format!("{} online", c.online.get().len()),
    };
    view! {
        <div class="top">
            <button class="ib back" on:click=move |_| c.screen.set(Screen::Home) aria-label="Voltar">"←"</button>
            {move || c.cur_dm.get().map(|u| view! { <button on:click=move |_| c.card.set(Some(u.id))><Av c=c id=u.id name=u.display_name.clone() size=36 status=true /></button> })}
            <h2>{move || c.cur_title.get()}<small>{sub}</small></h2>
            <button class="ib" on:click=move |_| c.screen.set(Screen::Members) aria-label="Membros">"👥"</button>
        </div>
        <div id="msgs" class="msgs" class:flat=move || !c.th_bubbles.get()>
            <For each=move || c.msgs.get() key=|m| (m.id, m.edited, m.content.clone(), m.reactions.len()) children=move |m| view! { <Bubble c=c m=m /> } />
        </div>
        <form class="compose" on:submit=send>
            <input placeholder=move || format!("Mensagem em {}", c.cur_title.get()) autocomplete="off" prop:value=move || text.get() on:input=move |e| set_text.set(event_target_value(&e)) />
            <button class="send" type="submit" aria-label="Enviar">"➤"</button>
        </form>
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
