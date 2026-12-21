//! Tela principal: barra do servidor + DMs, coluna de canais (sempre aberta), conversa em balões
//! e membros. A base é a do celular; no PC as mesmas peças ficam lado a lado (só CSS).
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::call;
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
        <div class="home" class:in-chat=move || c.under.get() == Screen::Chat class:indm=move || c.cur_dm.get().is_some() class:nomem=move || !c.show_members.get() || c.cur.get().is_none() || c.cur_dm.get().is_some()>
            <Rail c=c />
            <Channels c=c />
            <main class="chat">
                <Show when=move || c.cur.get().is_some() fallback=move || view! { <div class="empty">"Escolha um canal ou uma conversa"</div> }>
                    <Chat c=c />
                </Show>
            </main>
            <aside class="members"><MemberList c=c /></aside>
            <Show when=move || c.sheet.get()><NewChat c=c /></Show>
        </div>
    }
}

/// Barra da esquerda: o servidor (foto, ou o nome quando não tem foto) e, embaixo, as DMs.
#[component]
fn Rail(c: Ctx) -> impl IntoView {
    view! {
        <nav class="rail">
            <button class="item" class:sel=move || c.cur_dm.get().is_none() on:click=move |_| back_to_server(c) aria-label="Servidor">
                <span class="pill"></span><GuildIcon c=c size=48 />
            </button>
            <div class="sep"></div>
            <div class="rl">"DMs"</div>
            <For each=move || c.dms.get().items key=|d| (d.user.id, d.pinned, d.channel_id) children=move |d| {
                let u = d.user.clone();
                let u2 = u.clone();
                let id = u.id;
                view! {
                    <button class="item" class:sel=move || c.cur_dm.get().is_some_and(|x| x.id == id) on:click=move |_| open_dm_with(c, u2.clone()) title=u.display_name.clone() aria-label=u.display_name.clone()>
                        <span class="pill"></span>
                        <Av c=c id=u.id name=u.display_name.clone() size=44 status=true />
                        {d.pinned.then(|| view! { <span class="pin"><I n="pin" class="xs" /></span> })}
                        <Show when=move || d.channel_id.is_some_and(|cid| c.unread.get().contains(&cid))><span class="unr"></span></Show>
                    </button>
                }
            } />
            <button class="add" on:click=move |_| c.sheet.set(true) aria-label="Nova conversa" title="Nova conversa"><I n="plus" /></button>
            // na DM (PC) a coluna de canais some: microfone, fone, call e configurações ficam aqui embaixo
            <div class="rail-me">
                <Show when=move || c.voice.get().is_some()>
                    <button class="ib red" on:click=move |_| call::hangup(c) aria-label="Sair da call" title="Sair da call"><I n="hangup" /></button>
                </Show>
                <button class="ib" class:red=move || c.mic_off.get() on:click=move |_| call::toggle_mic(c) aria-label="Microfone" title="Microfone">{move || view! { <I n=if c.mic_off.get() { "mic-off" } else { "mic" } /> }}</button>
                <button class="ib" class:red=move || c.deaf.get() on:click=move |_| call::toggle_deaf(c) aria-label="Fone" title="Fone">{move || view! { <I n=if c.deaf.get() { "headphones-off" } else { "headphones" } /> }}</button>
                <button class="ib" on:click=move |_| c.screen.set(Screen::Settings) aria-label="Configurações" title="Configurações"><I n="gear" /></button>
                {move || c.user.get().map(|u| view! {
                    <button class="me" on:click=move |_| c.screen.set(Screen::Profile) aria-label="Meu perfil" title="Meu perfil"><Av c=c id=u.id name=u.display_name.clone() size=40 status=true /></button>
                })}
            </div>
        </nav>
    }
}

/// Quem está no canal de voz, logo abaixo dele (como no app de PC). Aparece com a call minimizada.
fn voice_people(c: Ctx, id: Id) -> impl IntoView {
    move || {
        c.vstates
            .get()
            .into_iter()
            .filter(|s| s.channel_id == id)
            .map(|s| {
                let uid = s.user.id;
                let col = member_name_color(c, uid);
                let sid = uid.to_string();
                view! {
                    <button class="vp" on:click=move |_| c.card.set(Some(uid))>
                        <span class="vpa" class:talk=move || c.speaking.get().contains(&sid)><Av c=c id=uid name=s.user.display_name.clone() size=22 /></span>
                        <span class="vpn" style=format!("color:{col}")>{s.user.display_name.clone()}</span>
                        {plat_icon(&s.status.platform, "xs")}
                        <span class="vsp"></span>
                        {s.status.sharing.then(|| view! { <b class="live">"AO VIVO"</b> })}
                        {(!s.status.watching.is_empty()).then(|| view! { <I n="eye" class="sm mute" /> })}
                        {(s.status.self_mute || s.forced_mic).then(|| view! { <I n="mic-off" class=if s.forced_mic { "sm red" } else { "sm mute" } /> })}
                        {(s.status.self_deaf || s.forced_deaf).then(|| view! { <I n="headphones-off" class=if s.forced_deaf { "sm red" } else { "sm mute" } /> })}
                    </button>
                }
            })
            .collect_view()
    }
}

fn chan_row(c: Ctx, ch: Channel) -> impl IntoView {
    let id = ch.id;
    let voice = ch.kind == ChannelKind::Voice;
    let open = ch.clone();
    let name = ch.name.clone();
    view! {
        <button class="ch" class:sel=move || c.cur.get().is_some_and(|x| x.id == id) || c.voice.get() == Some(id) class:unread=move || c.unread.get().contains(&id) on:click=move |_| {
            if voice { call::enter(c, id, open.name.clone()) } else { open_channel(c, open.clone(), format!("# {}", open.name), None) }
        }>
            <I n=if voice { "volume" } else { "hash" } class="sm" />
            <b>{name}</b>
            {ch.restricted.then(|| view! { <I n="lock" class="xs mute" /> })}
            <span class="udot"></span>
        </button>
        {voice.then(|| voice_people(c, id))}
    }
}

#[component]
fn Channels(c: Ctx) -> impl IntoView {
    let loose = move || {
        let mut v: Vec<Channel> = c.channels.get().into_iter().filter(|x| x.category_id.is_none() && !x.name.starts_with("dm-")).collect();
        v.sort_by_key(|x| (x.kind == ChannelKind::Voice, x.position, x.id));
        v
    };
    let cats = move || {
        let mut k = c.cats.get();
        k.sort_by_key(|x| (x.position, x.id));
        k.into_iter()
            .map(|k| {
                let list = c.channels.get().into_iter().filter(|x| x.category_id == Some(k.id) && !x.name.starts_with("dm-")).collect::<Vec<_>>();
                (k, list)
            })
            .collect::<Vec<_>>()
    };
    let vname = move || {
        let id = c.voice.get()?;
        c.channels.get().into_iter().find(|x| x.id == id).map(|x| x.name)
    };
    view! {
        <section class="chans">
            <header class="srvh">
                <b>{move || c.guild.get().map(|g| g.name).unwrap_or_default()}</b>
            </header>
            <div class="list">
                <For each=loose key=|ch| (ch.id, ch.name.clone(), ch.restricted) children=move |ch| chan_row(c, ch) />
                <For each=cats key=|(k, l)| (k.id, k.name.clone(), l.iter().map(|x| (x.id, x.name.clone(), x.restricted)).collect::<Vec<_>>()) children=move |(k, l)| {
                    let kid = k.id;
                    let shut = move || c.collapsed.get().contains(&kid);
                    view! {
                        <button class="cat" class:shut=shut on:click=move |_| toggle_cat(c, kid)><I n="angle-small-down" class="xs" />{k.name.to_uppercase()}</button>
                        <Show when=move || !shut()>{l.clone().into_iter().map(|ch| chan_row(c, ch)).collect_view()}</Show>
                    }
                } />
            </div>
            {move || vname().map(|n| view! {
                <div class="vconn">
                    <I n="signal" class="sm ok" />
                    <button class="vc" on:click=move |_| c.screen.set(Screen::Call)><b>"Voz conectada"</b><small>{n}</small></button>
                    {call::can_share().then(|| view! { <button class="ib" class:on=move || c.scr.get() on:click=move |_| call::toggle_screen(c) aria-label="Transmitir tela" title="Transmitir tela"><I n="screen" class="sm" /></button> })}
                    <button class="ib red" on:click=move |_| call::hangup(c) aria-label="Sair da call" title="Sair da call"><I n="hangup" class="sm" /></button>
                    <CallPeople c=c />
                </div>
            })}
            {move || c.user.get().map(|u| {
                let uid = u.id;
                let nm = u.display_name.clone();
                view! {
                    <footer class="ubar">
                        <button class="who" on:click=move |_| c.screen.set(Screen::Profile) aria-label="Meu perfil">
                            <Av c=c id=uid name=nm.clone() size=36 status=true />
                            <span><b><CName c=c id=uid name=nm.clone() /></b><small>"online"</small></span>
                        </button>
                        <button class="ib" class:red=move || c.mic_off.get() on:click=move |_| call::toggle_mic(c) aria-label="Microfone" title="Microfone">{move || view! { <I n=if c.mic_off.get() { "mic-off" } else { "mic" } /> }}</button>
                        <button class="ib" class:red=move || c.deaf.get() on:click=move |_| call::toggle_deaf(c) aria-label="Fone" title="Fone">{move || view! { <I n=if c.deaf.get() { "headphones-off" } else { "headphones" } /> }}</button>
                        <button class="ib" on:click=move |_| c.screen.set(Screen::Settings) aria-label="Configurações" title="Configurações"><I n="gear" /></button>
                    </footer>
                }
            })}
        </section>
    }
}

/// Membros agrupados por cargo (online primeiro), usados na coluna do PC e na tela do celular.
pub fn member_groups(c: Ctx, q: &str) -> Vec<(String, Vec<MemberInfo>)> {
    let q = q.to_lowercase();
    let mut out: Vec<(i32, String, Vec<MemberInfo>)> = vec![];
    let mut offline = vec![];
    let mut plain = vec![];
    let online_set = c.online.get();
    for m in c.members.get().into_iter().filter(|m| !m.disabled && (q.is_empty() || m.user.display_name.to_lowercase().contains(&q) || m.user.username.to_lowercase().contains(&q))) {
        if !(m.online || online_set.contains(&m.user.id)) {
            offline.push(m);
            continue;
        }
        match top_role(c, &m).filter(|r| (r.separate && r.base != "member") || r.base == "owner") {
            Some(r) => match out.iter_mut().find(|g| g.0 == r.position) {
                Some(g) => g.2.push(m),
                None => out.push((r.position, r.name.to_uppercase(), vec![m])),
            },
            None => plain.push(m),
        }
    }
    out.sort_by_key(|g| g.0);
    let mut v: Vec<(String, Vec<MemberInfo>)> = out.into_iter().map(|g| (g.1, g.2)).collect();
    if !plain.is_empty() {
        v.push(("MEMBROS".into(), plain));
    }
    if !offline.is_empty() {
        v.push(("OFFLINE".into(), offline));
    }
    v
}

#[component]
pub fn MemberList(c: Ctx, #[prop(optional)] q: Option<ReadSignal<String>>) -> impl IntoView {
    let groups = move || member_groups(c, &q.map(|q| q.get()).unwrap_or_default());
    view! {
        <For each=groups key=|g| (g.0.clone(), g.1.iter().map(|m| (m.user.id, m.user.display_name.clone())).collect::<Vec<_>>()) children=move |g| {
            let title = format!("{} — {}", g.0, g.1.len());
            let off = g.0 == "OFFLINE";
            view! {
                <div class="mg">{title}</div>
                {g.1.into_iter().map(|m| {
                    let id = m.user.id;
                    let col = member_name_color(c, id);
                    view! {
                        <button class="mem" class:off=off on:click=move |_| c.card.set(Some(id))>
                            <Av c=c id=id name=m.user.display_name.clone() size=32 status=true />
                            <span class="mn" style=format!("color:{col}")><CName c=c id=m.user.id name=m.user.display_name.clone() /></span>
                            {(!off).then(|| crate::ui::plat_icon(&m.platform, "xs"))}
                        </button>
                    }
                }).collect_view()}
            }
        } />
    }
}

#[component]
fn AttImg(c: Ctx, id: Id) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let (tok, base) = (c.tok(), c.base_url());
    spawn_local(async move {
        if let Ok(v) = blob_url2(&format!("{base}/attachments/{id}"), &tok, 0).await {
            url.set(v.as_string().unwrap_or_default());
            bottom_if_near("msgs");
        }
    });
    view! { <Show when=move || !url.get().is_empty()><img class="att-img" src=move || url.get() alt="" /></Show> }
}

/// Depois de uma imagem carregar, mantém a conversa no fim se a pessoa já estava lá.
fn bottom_if_near(id: &str) {
    let Some(e) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id(id)) else { return };
    if e.scroll_height() - e.scroll_top() - e.client_height() < 400 {
        e.set_scroll_top(e.scroll_height());
    }
}

#[component]
fn FileChip(c: Ctx, a: Attachment) -> impl IntoView {
    let (id, name) = (a.id, a.name.clone());
    let size = if a.size > 1_000_000 { format!("{:.1} MB", a.size as f64 / 1e6) } else { format!("{} KB", (a.size / 1000).max(1)) };
    view! {
        <button class="file" on:click=move |_| { let (u, t, n) = (format!("{}/attachments/{id}", c.base_url()), c.tok(), name.clone()); spawn_local(async move { let _ = download(&u, &t, &n).await; }) }>
            <I n="file" class="sm" /><b>{a.name.clone()}</b><small>{size}</small></button>
    }
}

#[component]
fn Bubble(c: Ctx, m: Message, #[prop(optional)] cont: bool, #[prop(optional)] more: bool) -> impl IntoView {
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
    // toque longo (celular), botão direito e o botão de ações (computador) abrem o menu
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
    let cancel = move |_| {
        gen.try_update(|g| *g += 1);
    };
    // citação: se a mensagem original foi apagada, diz isso em vez de mostrar uma barra vazia
    let quote = m.reply_to.clone().map(|r| {
        let snip = r.snippet.replace("**", "").replace("__", "").replace('*', "");
        let gone = snip.trim().is_empty() && r.author_name.trim().is_empty();
        view! {
            <div class="quote" class:gone=gone>
                <I n="reply" class="xs" />
                {if gone { view! { <span>"Mensagem apagada"</span> }.into_any() } else {
                    view! { <b>{ let (un, an) = (r.username.clone(), r.author_name.clone()); move || c.members.with(|v| v.iter().find(|m| m.user.username == un).map(|m| m.user.display_name.clone())).unwrap_or_else(|| an.clone()) }</b><span>{if snip.trim().is_empty() { "Anexo".to_string() } else { snip }}</span> }.into_any()
                }}
            </div>
        }
    });
    let author_id = m.author.id;
    view! {
        <div class="brow" class:mine=mine class:cont=cont id=format!("m-{mid}")>
            {(!mine && more).then(|| view! { <span class="bav-sp"></span> })}
            {(!mine && !more).then(|| view! { <button class="bav" on:click=move |_| c.card.set(Some(author_id))><Av c=c id=author_id name=m.author.display_name.clone() size=32 /></button> })}
            <div class="bub" on:touchstart=down on:touchend=cancel on:touchmove=cancel on:touchcancel=cancel
                on:contextmenu=move |e| { e.prevent_default(); c.menu.set(Some(m2.clone())) }>
                <button class="more" aria-label="Ações" on:click={let m3 = m.clone(); move |_| c.menu.set(Some(m3.clone()))}><I n="dots" class="sm" /></button>
                {(!mine && !is_dm && !cont).then(|| view! { <span class="nm click" style=format!("color:{color}") on:click=move |e| { e.stop_propagation(); c.card.set(Some(author_id)) }><CName c=c id=author_id name=m.author.display_name.clone() /></span> })}
                {quote}
                {m.pinned.then(|| view! { <span class="pinned"><I n="pin" class="xs" />"Fixada"</span> })}
                {crate::rich::view(&m.content, &my_name)}
                {atts.into_iter().map(|a| if a.removed {
                    // a imagem (ou o arquivo) foi para a Lixeira: o balão avisa em vez de ficar vazio
                    let t = if a.image { "Imagem apagada" } else { "Arquivo apagado" };
                    view! { <div class="att-gone"><I n=if a.image { "image" } else { "file" } class="sm" /><span>{t}</span></div> }.into_any()
                } else if a.image { view! { <AttImg c=c id=a.id /> }.into_any() } else { view! { <FileChip c=c a=a /> }.into_any() }).collect_view()}
                <span class="tm">{if m.edited { "editada · " } else { "" }}{hm(m.created_at as f64, h24)}</span>
                {(!rx.is_empty()).then(|| view! { <div class="rxs">{rx.into_iter().map(|(e, n, on)| { let e2 = e.clone(); view! {
                    <button class="rx" class:on=on on:click=move |_| { let e = e2.clone(); spawn_local(async move { if let Err(x) = c.api().react(cid, mid, &e).await { c.fail(x) } }) }>{e}" "{n}</button>
                } }).collect_view()}</div> })}
            </div>
        </div>
    }
}

/// Quem está na call em que eu estou (rostos pequenos + contagem).
#[component]
fn CallPeople(c: Ctx) -> impl IntoView {
    let people = move || {
        let Some(id) = c.voice.get() else { return vec![] };
        c.vstates.get().into_iter().filter(|s| s.channel_id == id).collect::<Vec<VoiceState>>()
    };
    view! {
        <button class="vpeople" on:click=move |_| c.screen.set(Screen::Call) aria-label="Abrir a call">
            <span class="avs">{move || people().into_iter().take(8).map(|s| {
                let sid = s.user.id.to_string();
                view! { <span class="sav" class:talk=move || c.speaking.get().contains(&sid) title=s.user.display_name.clone()><Av c=c id=s.user.id name=s.user.display_name.clone() size=22 /></span> }
            }).collect_view()}</span>
            <span class="cnt">{move || { let n = people().len(); if n == 1 { "1 na call".to_string() } else { format!("{n} na call") } }}</span>
        </button>
    }
}

/// Faixa "Voz conectada" na conversa (celular): quem está na call e botões rápidos, com ela minimizada.
#[component]
fn CallStrip(c: Ctx) -> impl IntoView {
    let name = move || {
        let id = c.voice.get()?;
        Some(c.channels.get().into_iter().find(|x| x.id == id).map(|x| x.name).unwrap_or_default())
    };
    view! {
        {move || name().map(|n| view! {
            <div class="callstrip">
                <button class="cs-open" on:click=move |_| c.screen.set(Screen::Call) aria-label="Abrir a call">
                    <I n="signal" class="sm ok" />
                    <span class="cs-t"><b>"Voz conectada"</b><small>{n}</small></span>
                </button>
                <CallPeople c=c />
                <button class="ib" class:red=move || c.mic_off.get() on:click=move |_| call::toggle_mic(c) aria-label="Microfone" title="Microfone">{move || view! { <I n=if c.mic_off.get() { "mic-off" } else { "mic" } class="sm" /> }}</button>
                <button class="ib red" on:click=move |_| call::hangup(c) aria-label="Sair da call" title="Sair da call"><I n="hangup" class="sm" /></button>
            </div>
        })}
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
    let members_btn = move |_| {
        if wide() {
            let v = !c.show_members.get_untracked();
            c.show_members.set(v);
            sset("show_members", if v { "1" } else { "0" });
        } else {
            c.screen.set(Screen::Members)
        }
    };
    let title = move || c.cur_title.get().trim_start_matches("# ").to_string();
    // mensagens seguidas da mesma pessoa (até 5 min) ficam juntas, sem repetir foto e nome
    let grouped = move || {
        let v = c.msgs.get();
        // junta com a anterior? (mesma pessoa, até 5 min, sem ser resposta)
        let joins = |k: usize| k > 0 && k < v.len() && v[k - 1].author.id == v[k].author.id && v[k].created_at - v[k - 1].created_at < 300_000 && v[k].reply_to.is_none();
        // o nome vai na primeira do grupo e a foto na última
        (0..v.len()).map(|k| (v[k].clone(), joins(k), joins(k + 1))).collect::<Vec<_>>()
    };
    view! {
        <header class="chh">
            <button class="ib back" on:click=move |_| if c.cur_dm.get_untracked().is_some() { back_to_server(c) } else { c.screen.set(Screen::Home) } aria-label="Voltar"><I n="arrow-left" /></button>
            {move || match c.cur_dm.get() {
                Some(u) => view! { <button class="dmav" on:click=move |_| c.card.set(Some(u.id))><Av c=c id=u.id name=u.display_name.clone() size=30 status=true /></button> }.into_any(),
                None => view! { <I n="hash" class="mute" /> }.into_any(),
            }}
            // na conversa direta o nome também abre o perfil da pessoa
            <h2 class:click=move || c.cur_dm.get().is_some() on:click=move |_| if let Some(u) = c.cur_dm.get_untracked() { c.card.set(Some(u.id)) }>{title}</h2>
            <span class="sp"></span>
            <Show when=move || c.cur_dm.get().is_none()>
                <Show when=move || c.cur_dm.get().is_none()>
                    <button class="ib" class:on=move || c.show_members.get() on:click=members_btn aria-label="Membros" title="Membros"><I n="users" /></button>
                </Show>
            </Show>
        </header>
        <CallStrip c=c />
        <div id="msgs" class="msgs" class:flat=move || !c.th_bubbles.get()>
            <div class="msgs-top"></div>
            <For each=grouped key=|(m, cont, more)| (m.id, *cont, *more, m.edited, m.content.clone(), m.pinned, m.reactions.iter().map(|r| format!("{}{:?}", r.emoji, r.users)).collect::<String>()) children=move |(m, cont, more)| view! { <Bubble c=c m=m cont=cont more=more /> } />
        </div>
        {move || sugg().map(|(at, list)| view! {
            <div class="sugg">{list.into_iter().map(|(k, label)| {
                let k2 = k.clone();
                view! { <button type="button" on:pointerdown=|e| e.prevent_default() on:click=move |_| { let t = text.get_untracked(); set_text.set(format!("{}@{} ", &t[..at], k2)); focus("composer") }>
                    <b>"@"{k}</b><small>{label}</small></button> }
            }).collect_view()}</div>
        })}
        {move || c.reply.get().map(|m| view! {
            <div class="ctx-bar"><I n="reply" class="sm" /><span>"Respondendo a "<b>{m.author.display_name.clone()}</b></span>
                <button class="ib" on:click=move |_| c.reply.set(None) aria-label="Cancelar"><I n="close" class="sm" /></button></div>
        })}
        {move || c.editing.get().map(|_| view! {
            <div class="ctx-bar"><I n="pencil" class="sm" /><span>"Editando mensagem"</span>
                <button class="ib" on:click=move |_| { c.editing.set(None); set_text.set(String::new()) } aria-label="Cancelar"><I n="close" class="sm" /></button></div>
        })}
        {move || {
            let cid = c.cur.get().map(|x| x.id)?;
            let names: Vec<String> = c.typing.get().into_iter().filter(|x| x.0 == cid).map(|x| x.2).collect();
            (!names.is_empty()).then(|| view! { <div class="typing"><span class="dots"><i></i><i></i><i></i></span>{match names.len() {
                1 => format!("{} está digitando…", names[0]),
                2 => format!("{} e {} estão digitando…", names[0], names[1]),
                _ => "Várias pessoas estão digitando…".to_string(),
            }}</div> })
        }}
        <form class="comp" on:submit=send>
            <div class="fmt">
                <button type="button" on:pointerdown=|e| e.prevent_default() on:click=fmt("**") aria-label="Negrito"><b>"B"</b></button>
                <button type="button" on:pointerdown=|e| e.prevent_default() on:click=fmt("*") aria-label="Itálico"><i>"I"</i></button>
                <button type="button" on:pointerdown=|e| e.prevent_default() on:click=fmt("__") aria-label="Sublinhado"><u>"U"</u></button>
            </div>
            <div class="row-in">
                <EmojiPick on_pick=Callback::new(move |e: String| { set_text.update(|t| t.push_str(&e)); focus_composer() }) />
                <button type="button" class="ib" on:click=attach aria-label="Anexar" title="Anexar" disabled=move || c.editing.get().is_some()><I n="paperclip" /></button>
                <input id="composer" placeholder=move || format!("Mensagem em {}", c.cur_title.get().replacen("# ", "#", 1)) autocomplete="off" enterkeyhint="send" prop:value=move || text.get() on:input=move |e| { let v = event_target_value(&e); if !v.is_empty() { send_typing(c) } set_text.set(v) } />
                <button class="send" type="submit" aria-label="Enviar"><I n="send" class="sm" /></button>
            </div>
        </form>
        <MsgMenu c=c />
    }
}

/// Menu da mensagem: reagir, responder, editar, fixar, copiar, apagar.
/// No celular sobe de baixo; no PC abre no meio da tela.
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
                        <div class="card">
                            <button class="li" on:click=move |_| { c.editing.set(None); c.reply.set(Some(m_reply.clone())); c.menu.set(None); focus("composer") }><I n="reply" /><b>"Responder"</b></button>
                            {mine.then(|| view! { <button class="li" on:click=move |_| { c.reply.set(None); c.editing.set(Some(m_edit.clone())); c.menu.set(None) }><I n="pencil" /><b>"Editar"</b></button> })}
                            {can_pin.then(|| view! { <button class="li" on:click=move |_| run(Box::pin(async move { c.api().pin(cid, mid, !pinned).await }))><I n="pin" /><b>{if pinned { "Desafixar" } else { "Fixar" }}</b></button> })}
                            <button class="li" on:click=move |_| { copy_text(&m_copy); c.menu.set(None) }><I n="copy" /><b>"Copiar texto"</b></button>
                            {can_del.then(|| view! { <button class="li danger-t" on:click=move |_| run(Box::pin(async move { c.api().delete_msg(cid, mid).await }))><I n="trash" /><b>"Apagar"</b></button> })}
                        </div>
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
                <div class="sheet-h"><h2>"Nova conversa"</h2><button class="ib" on:click=move |_| c.sheet.set(false) aria-label="Fechar"><I n="close" class="sm" /></button></div>
                <label class="search"><I n="search" class="sm" /><input placeholder="Buscar pessoa" on:input=move |e| set_q.set(event_target_value(&e)) /></label>
                <div class="label">{move || format!("PESSOAS COM CHAT LIBERADO · {}", c.people.get().len())}</div>
                <div class="list">
                    <For each=list key=|p| p.user.id children=move |p| {
                        let u = p.user.clone();
                        let id = u.id;
                        view! {
                            <button class="li" on:click=move |_| open_dm_with(c, u.clone())>
                                <Av c=c id=id name=p.user.display_name.clone() size=40 status=true />
                                <b>{p.user.display_name.clone()}<small>{move || if c.online.get().contains(&id) { "online" } else { "offline" }}</small></b>
                                <I n="message" class="mute" />
                            </button>
                        }
                    } />
                </div>
                <p class="mute small center" style="margin-top:10px">"Só aparecem contas ativas e com o chat liberado pelo dono."</p>
            </div>
        </div>
    }
}

/// Avisa que estou digitando (no máximo a cada 3 s), como o app de PC.
fn send_typing(c: Ctx) {
    thread_local! { static LAST: std::cell::Cell<f64> = const { std::cell::Cell::new(0.0) }; }
    let Some(ch) = c.cur.get_untracked() else { return };
    let n = now();
    if LAST.with(|l| n - l.get() < 3000.0) {
        return;
    }
    LAST.with(|l| l.set(n));
    spawn_local(async move {
        let _ = c.api().typing(ch.id).await;
    });
}

/// Os mesmos 40 emojis do seletor do app de PC (mesmas imagens Noto Color Emoji), na mesma ordem.
const EMOJIS: [&str; 40] = [
    "😀", "😂", "🤣", "😊", "😍", "😘", "😎", "🤔", "😢", "😭", "😡", "😮", "🙄", "😴", "🥳", "😅", "👍", "👎", "👏", "🙏",
    "🙌", "💪", "🔥", "❤️", "💔", "🎉", "💯", "✅", "❌", "⭐", "👀", "💀", "😆", "😉", "🤩", "😬", "🤝", "👋", "🎮", "🍕",
];

fn focus_composer() {
    use wasm_bindgen::JsCast;
    if let Some(el) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("composer")).and_then(|e| e.dyn_into::<web_sys::HtmlElement>().ok()) {
        let _ = el.focus();
    }
}

/// Botão de emoji ao lado do anexar: abre a grade de emojis em cima dele (como no app de PC).
#[component]
fn EmojiPick(on_pick: Callback<String>) -> impl IntoView {
    use wasm_bindgen::JsCast;
    let open = RwSignal::new(false);
    let outside = window_event_listener(leptos::ev::pointerdown, move |e| {
        if !open.get_untracked() { return }
        let inside = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).is_some_and(|el| el.closest(".epick, .ebtn").ok().flatten().is_some());
        if !inside { open.set(false) }
    });
    // Esc fecha a janelinha
    let esc = window_event_listener(leptos::ev::keydown, move |e| { if open.get_untracked() && e.key() == "Escape" { open.set(false) } });
    on_cleanup(move || { outside.remove(); esc.remove() });
    view! {
        <button type="button" class="ib ebtn" class:on=move || open.get() on:click=move |_| open.update(|o| *o = !*o) aria-label="Emoji" title="Emoji"><I n="smile" /></button>
        <Show when=move || open.get()>
            <div class="epick">
                {EMOJIS.iter().enumerate().map(|(i, e)| view! {
                    <button type="button" on:click=move |_| on_pick.run(e.to_string()) aria-label=*e title=*e><img src=format!("emoji/e{i:02}.png") alt=*e /></button>
                }).collect_view()}
            </div>
        </Show>
    }
}
