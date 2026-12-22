//! Tela principal: barra do servidor + DMs, coluna de canais (sempre aberta), conversa em balões
//! e membros. A base é a do celular; no PC as mesmas peças ficam lado a lado (só CSS).
use gloo_timers::future::TimeoutFuture;
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::prelude::*;

use crate::call;
use crate::logtext::search_key;
use crate::state::*;
use crate::ui::*;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    async fn blob_url2(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
}

/// O que fica embaixo das janelas: barra do servidor, canais (ou as conversas diretas, no PC),
/// conversa ou call, e membros. No celular aparece uma parte por vez (só CSS).
#[component]
pub fn HomeShell(c: Ctx) -> impl IntoView {
    let under = Memo::new(move |_| c.under.get());
    view! {
        <Top0 c=c />
        <div class="home" class:in-chat=move || matches!(under.get(), Screen::Chat | Screen::Members) class:incall=move || under.get() == Screen::Call
            class:dm=move || c.cur_dm.get().is_some() class:nomem=move || !c.show_members.get() || c.cur_dm.get().is_some()>
            <Rail c=c />
            <Side c=c />
            {move || match under.get() {
                Screen::Call => view! { <call::CallScreen c=c /> }.into_any(),
                Screen::Members => view! { <MembersPage c=c /> }.into_any(),
                _ => view! {
                    <main class="chat" class:bz=move || c.look.get().bubbles>
                        <Show when=move || c.cur.get().is_some() fallback=move || view! { <div class="empty">"Escolha um canal ou uma conversa"</div> }>
                            <Chat c=c />
                        </Show>
                    </main>
                }.into_any(),
            }}
            <aside class="mem"><MemberList c=c /></aside>
        </div>
        <Show when=move || c.sheet.get()><NewChat c=c /></Show>
        <Show when=move || c.quick.get()><QuickSearch c=c /></Show>
    }
}

/// Faixa do topo no PC: marca e busca.
#[component]
fn Top0(c: Ctx) -> impl IntoView {
    view! {
        <div class="top0">{crate::auth::logo_topo()}"Novinho"
            <button class="q" on:click=move |_| c.quick.set(true)><I n="search" class="xs" />"Buscar pessoas e canais"<kbd>"Ctrl K"</kbd></button></div>
    }
}

/// Quantas mensagens não lidas; sem a conta certa (chegaram com o site fechado) mostra só a bolinha.
fn badge(c: Ctx, cid: Id) -> impl IntoView {
    move || c.unread.with(|u| u.contains(&cid)).then(|| match c.unread_n.with(|u| u.get(&cid).copied()) {
        Some(n) => view! { <span class="badge">{if n > 99 { "99+".to_string() } else { n.to_string() }}</span> }.into_any(),
        None => view! { <span class="badge dotb"></span> }.into_any(),
    })
}

/// Barra da esquerda: o servidor e, embaixo, as conversas diretas (fixadas com o alfinete).
#[component]
fn Rail(c: Ctx) -> impl IntoView {
    view! {
        <nav class="rail">
            <button class="it" class:sel=move || c.cur_dm.get().is_none() on:click=move |_| back_to_server(c) aria-label="Servidor" title=move || c.guild.get().map(|g| g.name).unwrap_or_default()>
                <GuildIcon c=c size=46 />
            </button>
            <div class="sep"></div>
            <For each=move || c.dms.get().items key=|d| (d.user.id, d.pinned, d.channel_id) children=move |d| {
                let u = d.user.clone();
                let u2 = u.clone();
                let id = u.id;
                view! {
                    <button class="it" class:sel=move || c.cur_dm.get().is_some_and(|x| x.id == id) on:click=move |_| open_dm_with(c, u2.clone()) title=u.display_name.clone() aria-label=u.display_name.clone()>
                        <Av c=c id=u.id name=u.display_name.clone() size=46 status=true />
                        {d.channel_id.map(|cid| badge(c, cid))}
                        {d.pinned.then(|| view! { <span class="pinm"><I n="pin-fill" class="xs" /></span> })}
                    </button>
                }
            } />
            <button class="add" on:click=move |_| c.sheet.set(true) aria-label="Nova conversa" title="Nova conversa"><I n="plus" /></button>
        </nav>
    }
}

/// Quem está no canal de voz, logo abaixo dele (como no app de PC).
fn voice_people(c: Ctx, id: Id) -> impl IntoView {
    move || {
        c.vstates
            .get()
            .into_iter()
            .filter(|s| s.channel_id == id)
            .map(|s| {
                let uid = s.user.id;
                let sid = uid.to_string();
                view! {
                    <button class="vp" title=s.user.display_name.clone() on:click=move |_| c.card.set(Some(uid))>
                        <span class="vpa" class:talk=move || c.speaking.get().contains(&sid)><Av c=c id=uid name=s.user.display_name.clone() size=24 /></span>
                        <span class="vpn" style=move || format!("color:{}", member_name_color(c, uid))>{s.user.display_name.clone()}</span>
                        {plat_icon(&s.status.platform, "xs")}
                        <span class="sp"></span>
                        {s.status.sharing.then(|| view! { <span class="live">"AO VIVO"</span> })}
                        {(!s.status.watching.is_empty()).then(|| view! { <I n="eye" class="xs mute" /> })}
                        {(s.status.self_mute || s.forced_mic).then(|| view! { <I n="mic-off" class=if s.forced_mic { "xs redt" } else { "xs mute" } /> })}
                        {(s.status.self_deaf || s.forced_deaf).then(|| view! { <I n="headphones-off" class=if s.forced_deaf { "xs redt" } else { "xs mute" } /> })}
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
    // com a call aberta o destaque é dela; senão, da conversa
    let sel = move || if c.under.get() == Screen::Call { voice && c.voice.get() == Some(id) } else { c.cur.get().is_some_and(|x| x.id == id) };
    view! {
        <button class="ch" class:sel=sel class:con=move || c.voice.get() == Some(id) class:un=move || c.unread.get().contains(&id) on:click=move |_| {
            if voice { call::enter(c, id, open.name.clone()) } else { open_channel(c, open.clone(), format!("# {}", open.name), None) }
        }>
            <I n=if voice { "volume" } else { "hash" } class="sm" />
            <span class="n">{name}</span>
            {ch.restricted.then(|| view! { <I n="lock" class="xs" /> })}
            <span class="sp"></span>
            {badge(c, id)}
        </button>
        {voice.then(|| voice_people(c, id))}
    }
}

/// Segunda coluna: os canais do servidor ou, com uma conversa direta aberta, a lista delas.
#[component]
fn Side(c: Ctx) -> impl IntoView {
    let dm = Memo::new(move |_| c.cur_dm.get().is_some());
    view! {
        <section class="chans">
            {move || if dm.get() { view! { <DmList c=c /> }.into_any() } else { view! { <Channels c=c /> }.into_any() }}
            <Dock c=c />
        </section>
    }
}

#[component]
fn DmList(c: Ctx) -> impl IntoView {
    view! {
        <div class="dmh">"Conversas diretas"</div>
        <div class="list">
            <For each=move || c.dms.get().items key=|d| (d.user.id, d.pinned, d.channel_id, d.last_at) children=move |d| {
                let u = d.user.clone();
                let id = u.id;
                view! {
                    <button class="ch dmr" class:sel=move || c.cur_dm.get().is_some_and(|x| x.id == id) class:un=move || d.channel_id.is_some_and(|x| c.unread.get().contains(&x)) on:click=move |_| open_dm_with(c, u.clone())>
                        <Av c=c id=id name=d.user.display_name.clone() size=32 status=true />
                        <span class="n"><CName c=c id=id name=d.user.display_name.clone() /></span>
                        {d.pinned.then(|| view! { <I n="pin-fill" class="xs" /> })}
                        {d.channel_id.map(|cid| badge(c, cid))}
                        {d.last_at.filter(|t| *t > 0).map(|t| view! { <time>{move || short_when(t as f64, !c.look.get().hour12)}</time> })}
                    </button>
                }
            } />
        </div>
    }
}

/// "7 membros · 5 online".
pub fn count_line(c: Ctx) -> String {
    let on = c.online.get();
    let (n, o) = c.members.with(|v| {
        let v: Vec<_> = v.iter().filter(|m| !m.disabled).collect();
        (v.len(), v.iter().filter(|m| m.online || on.contains(&m.user.id)).count())
    });
    format!("{n} {} · {o} online", if n == 1 { "membro" } else { "membros" })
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
    view! {
        <div class="cover"><GuildBanner c=c />
            <div class="ct"><GuildIcon c=c size=46 /><span><b>{move || c.guild.get().map(|g| g.name).unwrap_or_default()}</b><small>{move || count_line(c)}</small></span>
                <button class="ib csr" on:click=move |_| c.quick.set(true) aria-label="Buscar pessoas e canais"><I n="search" /></button></div>
        </div>
        <div class="list">
            <Show when=move || c.guild.with(|g| g.is_some()) && c.chans_ok.get() && c.cats.with(|v| v.is_empty()) && loose().is_empty()><p class="hb nada">"Nenhum canal ainda."</p></Show>
            <For each=loose key=|ch| (ch.id, ch.name.clone(), ch.restricted) children=move |ch| chan_row(c, ch) />
            <For each=cats key=|(k, l)| (k.id, k.name.clone(), l.iter().map(|x| (x.id, x.name.clone(), x.restricted)).collect::<Vec<_>>()) children=move |(k, l)| {
                let kid = k.id;
                let shut = move || c.collapsed.get().contains(&kid);
                view! {
                    <button class="cat" class:shut=shut on:click=move |_| toggle_cat(c, kid)><I n="angle-small-down" class="xs" />{k.name.clone()}</button>
                    <Show when=move || !shut()>{l.clone().into_iter().map(|ch| chan_row(c, ch)).collect_view()}</Show>
                }
            } />
        </div>
    }
}

fn voice_name(c: Ctx) -> Option<String> {
    let id = c.voice.get()?;
    Some(c.channels.with(|v| v.iter().find(|x| x.id == id).map(|x| x.name.clone())).unwrap_or_default())
}

fn mic_btn(c: Ctx, small: &'static str) -> impl IntoView {
    view! { <button class="ib" class:redt=move || c.mic_off.get() on:click=move |_| call::toggle_mic(c) aria-label="Microfone" title="Microfone">{move || view! { <I n=if c.mic_off.get() { "mic-off" } else { "mic" } class=small /> }}</button> }
}

/// Rodapé da coluna: a call em que estou e a minha barra (microfone, fone, configurações).
#[component]
fn Dock(c: Ctx) -> impl IntoView {
    view! {
        <div class="dock">
            {move || voice_name(c).map(|n| view! {
                <div class="vconn"><i class="dot"></i>
                    <button class="vc" on:click=move |_| c.screen.set(Screen::Call) aria-label="Abrir a call"><b>"Voz conectada"</b><small>{n}</small></button>
                    <button class="ib box" class:on=move || c.cam.get() on:click=move |_| call::toggle_cam(c) aria-label="Câmera" title="Câmera"><IOn n="camera" on=c.cam class="sm" /></button>
                    {call::can_share().then(|| view! { <button class="ib box" class:on=move || c.scr.get() on:click=move |_| call::toggle_screen(c) aria-label="Transmitir tela" title="Transmitir tela"><IOn n="screen" on=c.scr class="sm" /></button> })}
                    <button class="ib hang" on:click=move |_| call::hangup(c) aria-label="Sair da call" title="Sair da call"><I n="hangup" class="sm" /></button>
                </div>
            })}
            {move || c.user.get().map(|u| {
                let uid = u.id;
                view! {
                    <div class="ubar">
                        <button class="who" on:click=move |_| c.card.set(Some(uid)) aria-label="Meu perfil" title="Meu perfil">
                            <Av c=c id=uid name=u.display_name.clone() size=38 status=true />
                            <span><b><CName c=c id=uid name=u.display_name.clone() /></b><small>"Disponível"</small></span>
                        </button>
                        {mic_btn(c, "")}
                        <button class="ib" class:redt=move || c.deaf.get() on:click=move |_| call::toggle_deaf(c) aria-label="Fone" title="Fone">{move || view! { <I n=if c.deaf.get() { "headphones-off" } else { "headphones" } /> }}</button>
                        <button class="ib" on:click=move |_| c.screen.set(Screen::Settings) aria-label="Configurações" title="Configurações"><I n="gear" /></button>
                    </div>
                }
            })}
        </div>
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
                None => out.push((r.position, r.name.clone(), vec![m])),
            },
            None => plain.push(m),
        }
    }
    out.sort_by_key(|g| g.0);
    let mut v: Vec<(String, Vec<MemberInfo>)> = out.into_iter().map(|g| (g.1, g.2)).collect();
    if !plain.is_empty() {
        v.push(("Membros".into(), plain));
    }
    if !offline.is_empty() {
        v.push(("Offline".into(), offline));
    }
    v
}

#[component]
pub fn MemberList(c: Ctx, #[prop(optional)] q: Option<ReadSignal<String>>) -> impl IntoView {
    let groups = move || member_groups(c, &q.map(|q| q.get()).unwrap_or_default());
    view! {
        <For each=groups key=|g| (g.0.clone(), g.1.iter().map(|m| (m.user.id, m.user.display_name.clone())).collect::<Vec<_>>()) children=move |g| {
            let title = format!("{} — {}", g.0, g.1.len());
            let off = g.0 == "Offline";
            view! {
                <div class="mg" title=title.clone()>{title.clone()}</div>
                {g.1.into_iter().map(|m| {
                    let id = m.user.id;
                    view! {
                        <button class="mm" class:off=off title=m.user.display_name.clone() on:click=move |_| c.card.set(Some(id))>
                            <Av c=c id=id name=m.user.display_name.clone() size=34 status=true />
                            <span class="mn" style=move || format!("color:{}", member_name_color(c, id))><CName c=c id=m.user.id name=m.user.display_name.clone() /></span>
                            {(!off).then(|| crate::ui::plat_icon(&m.platform, "xs"))}
                        </button>
                    }
                }).collect_view()}
            }
        } />
    }
}

/// Lista de membros do celular (no PC eles ficam na coluna da direita).
#[component]
fn MembersPage(c: Ctx) -> impl IntoView {
    let (q, set_q) = signal(String::new());
    view! {
        <main class="chat">
            <header class="chh"><button class="ib" on:click=move |_| c.screen.set(Screen::Chat) aria-label="Voltar"><I n="arrow-left" /></button>
                <h2>"Membros"<small class="mute">{move || count_line(c)}</small></h2></header>
            <div class="mpage">
                <label class="srch"><I n="search" class="sm" /><input placeholder="Buscar membro" on:input=move |e| set_q.set(event_target_value(&e)) /></label>
                <MemberList c=c q=q />
            </div>
        </main>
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

/// Texto de uma reação: a imagem do emoji (as mesmas do app) ou, se não for um dos 40, o próprio texto.
fn emo(e: &str) -> AnyView {
    match EMOJIS.iter().position(|x| *x == e) {
        Some(i) => view! { <img src=format!("/app/emoji/e{i:02}.png") alt=e.to_string() /> }.into_any(),
        None => e.to_string().into_any(),
    }
}

/// Como uma mensagem aparece em relação às vizinhas.
#[derive(Clone, PartialEq, Eq, Hash, Default)]
struct Place {
    /// "Hoje", "Ontem"… quando é a primeira do dia.
    day: Option<String>,
    /// Continua a anterior (mesma pessoa, até 5 min): não repete nome e hora.
    cont: bool,
    /// A próxima continua esta (nos balões, a foto fica na última).
    more: bool,
}

/// Uma mensagem, em linha (igual ao app) ou em balão (`c.look.bubbles`).
#[component]
fn Msg(c: Ctx, m: Message, at: Place) -> impl IntoView {
    let me = c.user.get_untracked();
    let my_id = me.as_ref().map(|u| u.id).unwrap_or(0);
    let my_name = me.map(|u| u.username).unwrap_or_default();
    let look = c.look.get_untracked();
    let (bub, h24) = (look.bubbles, !look.hour12);
    let mine = m.author.id == my_id;
    let is_dm = c.cur_dm.get_untracked().is_some();
    let can_pin = is_dm || c.perm_now("manage_messages");
    let atts: Vec<Attachment> = if m.attachments.is_empty() { m.attachment.clone().into_iter().collect() } else { m.attachments.clone() };
    let (cid, mid, pinned) = (m.channel_id, m.id, m.pinned);
    let rx: Vec<(String, usize, bool)> = m.reactions.iter().map(|r| (r.emoji.clone(), r.users.len(), r.users.contains(&my_id))).collect();
    // toque longo (celular), botão direito e os botões ao passar o mouse abrem as ações
    let gen = RwSignal::new(0u32);
    let (m1, m2, m3, m4) = (m.clone(), m.clone(), m.clone(), m.clone());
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
    let author = m.author.display_name.clone();
    let time = format!("{}{}", if m.edited { "editada · " } else { "" }, hm(m.created_at as f64, h24));
    let photo = {
        let author = author.clone();
        move |size: u32| view! { <button class="mav" on:click=move |_| c.card.set(Some(author_id)) aria-label="Ver perfil"><Av c=c id=author_id name=author.clone() size=size /></button> }
    };
    let name = move || view! { <b class="nm" style=move || format!("color:{}", member_name_color(c, author_id)) on:click=move |_| c.card.set(Some(author_id))><CName c=c id=author_id name=author.clone() /></b> };
    let left = if bub {
        if mine { ().into_any() } else if at.more { view! { <span class="mav sp34"></span> }.into_any() } else { photo(34).into_any() }
    } else if at.cont { view! { <span class="mav sp38">{hm(m.created_at as f64, h24)}</span> }.into_any() } else { photo(38).into_any() };
    let head = if bub {
        (!mine && !is_dm && !at.cont).then(name).into_any()
    } else {
        (!at.cont).then(|| view! { <div class="hd">{name()}<small>{time.clone()}</small></div> }).into_any()
    };
    view! {
        {at.day.map(|d| view! { <div class="day">{d}</div> })}
        <div class="m" class:me=bub && mine class:cont=at.cont class:more=at.more id=format!("m-{mid}")
            on:touchstart=down on:touchend=cancel on:touchmove=cancel on:touchcancel=cancel
            on:contextmenu=move |e| { e.prevent_default(); c.menu.set(Some(m2.clone())) }>
            {left}
            <div class="bd">
                {head}
                {quote}
                {pinned.then(|| view! { <span class="pinned"><I n="pin-fill" class="xs" />"Fixada"</span> })}
                <div class="tx">{crate::rich::view(&m.content, &my_name)}</div>
                {atts.into_iter().map(|a| if a.removed {
                    // a imagem (ou o arquivo) foi para a Lixeira: avisa em vez de ficar vazio
                    let t = if a.image { "Imagem apagada" } else { "Arquivo apagado" };
                    view! { <div class="att-gone"><I n=if a.image { "image" } else { "file" } class="sm" /><span>{t}</span></div> }.into_any()
                } else if a.image { view! { <AttImg c=c id=a.id /> }.into_any() } else { view! { <FileChip c=c a=a /> }.into_any() }).collect_view()}
                {(bub || (at.cont && m.edited)).then(|| view! { <small class="t">{if bub { time.clone() } else { "editada".into() }}</small> })}
                {(!rx.is_empty()).then(|| view! { <div class="rx">{rx.into_iter().map(|(e, n, on)| { let e2 = e.clone(); view! {
                    <button class:on=on on:click=move |_| { let e = e2.clone(); spawn_local(async move { if let Err(x) = c.api().react(cid, mid, &e).await { c.fail(x) } }) }>{emo(&e)}{n}</button>
                } }).collect_view()}</div> })}
            </div>
            <div class="tools">
                <button class="ib" title="Reagir" aria-label="Reagir" on:click=move |_| c.menu.set(Some(m3.clone()))><I n="smile" /></button>
                <button class="ib" title="Responder" aria-label="Responder" on:click=move |_| { c.editing.set(None); c.reply.set(Some(m4.clone())); focus("composer") }><I n="reply" /></button>
                {can_pin.then(|| view! { <button class="ib" title=if pinned { "Desafixar" } else { "Fixar" } aria-label="Fixar" on:click=move |_| spawn_local(async move { if let Err(e) = c.api().pin(cid, mid, !pinned).await { c.fail(e) } })><I n="pin" /></button> })}
                <button class="ib" title="Mais ações" aria-label="Mais ações" on:click=move |_| c.menu.set(Some(m.clone()))><I n="dots" /></button>
            </div>
        </div>
    }
}

/// Faixa "Voz conectada" na conversa (celular): quem está na call e botões rápidos, com ela minimizada.
#[component]
fn CallStrip(c: Ctx) -> impl IntoView {
    let people = move || {
        let id = c.voice.get();
        c.vstates.get().into_iter().filter(|s| Some(s.channel_id) == id).collect::<Vec<VoiceState>>()
    };
    view! {
        {move || voice_name(c).map(|n| view! {
            <div class="cstrip">
                <button class="cs-open" on:click=move |_| c.screen.set(Screen::Call) aria-label="Abrir a call">
                    <i class="dot"></i><span class="cs-t"><b>"Voz conectada"</b><small>{n}</small></span>
                    <span class="faces">{move || { let p = people(); let extra = p.len().saturating_sub(4); view! {
                        {p.into_iter().take(4).map(|s| {
                            let sid = s.user.id.to_string();
                            view! { <span class="sav" class:talk=move || c.speaking.get().contains(&sid)><Av c=c id=s.user.id name=s.user.display_name.clone() size=26 /></span> }
                        }).collect_view()}
                        {(extra > 0).then(|| view! { <small>{format!("+{extra}")}</small> })}
                    } }}</span>
                </button>
                {mic_btn(c, "sm")}
                <button class="ib redt" on:click=move |_| call::hangup(c) aria-label="Sair da call" title="Sair da call"><I n="hangup" class="sm" /></button>
            </div>
        })}
    }
}

/// Tira as marcas de formatação para mostrar um resumo numa linha só.
fn plain(m: &Message) -> String {
    let t = m.content.replace("**", "").replace("__", "").replace('*', "").replace('\n', " ");
    if t.trim().is_empty() { if m.attachment.as_ref().is_some_and(|a| a.image) { "Foto".into() } else { "Arquivo".into() } } else { t }
}

/// Vai até uma mensagem que está na tela.
fn jump(id: Id) {
    if let Some(e) = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id(&format!("m-{id}"))) {
        e.scroll_into_view();
        let _ = e.class_list().add_1("flash");
        spawn_local(async move {
            TimeoutFuture::new(1500).await;
            let _ = e.class_list().remove_1("flash");
        });
    }
}

/// Lista de mensagens fixadas (abre pelo alfinete do topo ou pela faixa "Fixada").
#[component]
fn PinList(c: Ctx) -> impl IntoView {
    view! {
        <div class="shade" on:click=move |_| c.pins_open.set(false)>
            <div class="sheet" on:click=|e| e.stop_propagation()>
                <div class="grab"></div>
                <div class="sh"><h2>"Mensagens fixadas"</h2><button class="ib" on:click=move |_| c.pins_open.set(false) aria-label="Fechar"><I n="close" class="sm" /></button></div>
                <div class="scr">
                    <Show when=move || c.pins.with(|v| v.is_empty())><p class="hb">"Nada fixado aqui ainda."</p></Show>
                    <For each=move || c.pins.get() key=|m| (m.id, m.edited, m.content.clone()) children=move |m| {
                        let (cid, id) = (m.channel_id, m.id);
                        let can = c.cur_dm.get_untracked().is_some() || c.perm_now("manage_messages");
                        view! {
                            <div class="card pinc">
                                <button class="pj" on:click=move |_| { c.pins_open.set(false); jump(id) }>
                                    <Av c=c id=m.author.id name=m.author.display_name.clone() size=34 />
                                    <span><b style={let a = m.author.id; move || format!("color:{}", member_name_color(c, a))}>{m.author.display_name.clone()}</b><small>{short_when(m.created_at as f64, !c.look.get_untracked().hour12)}</small><p>{plain(&m)}</p></span>
                                </button>
                                {can.then(|| view! { <button class="ib" title="Desafixar" aria-label="Desafixar" on:click=move |_| spawn_local(async move { if let Err(e) = c.api().pin(cid, id, false).await { c.fail(e) } })><I n="close" class="xs" /></button> })}
                            </div>
                        }
                    } />
                </div>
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
        let day = |k: usize| day_name(v[k].created_at as f64);
        let days: Vec<String> = (0..v.len()).map(day).collect();
        // junta com a anterior? (mesma pessoa, mesmo dia, até 5 min, sem ser resposta)
        let joins = |k: usize| k > 0 && k < v.len() && days[k] == days[k - 1] && v[k - 1].author.id == v[k].author.id && v[k].created_at - v[k - 1].created_at < 300_000 && v[k].reply_to.is_none();
        (0..v.len()).map(|k| (v[k].clone(), Place { day: (k == 0 || days[k] != days[k - 1]).then(|| days[k].clone()), cont: joins(k), more: joins(k + 1) })).collect::<Vec<_>>()
    };
    // trocou entre linhas e balões (ou 24 h e 12 h): redesenha as mensagens
    let style = Memo::new(move |_| { let l = c.look.get(); (l.bubbles, l.hour12) });
    Effect::new(move |_| { style.track(); bottom("msgs") });
    view! {
        <header class="chh">
            <button class="ib back" on:click=move |_| if c.cur_dm.get_untracked().is_some() { back_to_server(c) } else { c.screen.set(Screen::Home) } aria-label="Voltar"><I n="arrow-left" /></button>
            {move || match c.cur_dm.get() {
                Some(u) => { let id = u.id; view! { <button class="dmav" on:click=move |_| c.card.set(Some(id)) aria-label="Ver perfil"><Av c=c id=id name=u.display_name.clone() size=36 status=true /></button>
                    // o nome também abre o perfil da pessoa
                    <h2 class="click" on:click=move |_| c.card.set(Some(id))>{title}{move || if c.online.get().contains(&id) { view! { <small>"online"</small> }.into_any() } else { view! { <small class="mute">"offline"</small> }.into_any() }}</h2> }.into_any() }
                None => view! { <I n="hash" /><h2>{title}</h2> }.into_any(),
            }}
            <span class="sp"></span>
            <button class="ib" class:on=move || c.pins_open.get() on:click=move |_| { load_pins(c); c.pins_open.set(true) } aria-label="Mensagens fixadas" title="Mensagens fixadas"><IOn n="pin" on=c.pins_open /></button>
            <Show when=move || c.cur_dm.get().is_none()>
                <button class="ib mbtn" class:on=move || c.show_members.get() on:click=members_btn aria-label="Membros" title="Membros"><IOn n="users" on=c.show_members /></button>
            </Show>
        </header>
        <CallStrip c=c />
        {move || c.pins.with(|v| v.first().map(|m| (m.id, plain(m)))).map(|(_, t)| view! {
            <button class="pinbar" on:click=move |_| c.pins_open.set(true)><I n="pin-fill" class="sm" /><b>"Fixada"</b><span class="tx">{t}</span></button>
        })}
        <div id="msgs" class="msgs">
            <div class="msgs-top"></div>
            <Show when=move || c.msgs_ok.get() && c.msgs.with(|v| v.is_empty())><p class="hb nada">"Nenhuma mensagem por aqui ainda. Mande a primeira!"</p></Show>
            {move || { style.get(); view! {
                <For each=grouped key=|(m, at)| (m.id, at.clone(), m.edited, m.content.clone(), m.pinned, m.reactions.iter().map(|r| format!("{}{:?}", r.emoji, r.users)).collect::<String>()) children=move |(m, at)| view! { <Msg c=c m=m at=at /> } />
            } }}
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
            <button type="button" class="ib" on:click=attach aria-label="Anexar" title="Anexar" disabled=move || c.editing.get().is_some()><I n="paperclip" /></button>
            <input id="composer" placeholder=move || { let t = c.cur_title.get(); if c.cur_dm.get().is_some() { format!("Mensagem para {t}") } else { format!("Mensagem em {}", t.replacen("# ", "#", 1)) } } autocomplete="off" enterkeyhint="send" prop:value=move || text.get() on:input=move |e| { let v = event_target_value(&e); if !v.is_empty() { send_typing(c) } set_text.set(v) } />
            <EmojiPick on_pick=Callback::new(move |e: String| { set_text.update(|t| t.push_str(&e)); focus_composer() }) />
            <button class="send" type="submit" aria-label="Enviar"><I n="send" class="sm" /></button>
        </form>
        <Show when=move || c.pins_open.get()><PinList c=c /></Show>
    }
}

/// Menu da mensagem: reagir, responder, editar, fixar, copiar, apagar.
/// No celular sobe de baixo; no PC abre no meio da tela.
#[component]
pub fn MsgMenu(c: Ctx) -> impl IntoView {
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
                        <div class="emo">{["👍", "❤️", "😂", "😮", "😢", "🙏"].into_iter().map(|e| view! {
                            <button on:click=move |_| run(Box::pin(async move { c.api().react(cid, mid, e).await })) aria-label=e>{emo(e)}</button>
                        }).collect_view()}</div>
                        <div class="card">
                            <button class="li" on:click=move |_| { c.editing.set(None); c.reply.set(Some(m_reply.clone())); c.menu.set(None); focus("composer") }><I n="reply" />"Responder"</button>
                            {mine.then(|| view! { <button class="li" on:click=move |_| { c.reply.set(None); c.editing.set(Some(m_edit.clone())); c.menu.set(None) }><I n="pencil" />"Editar"</button> })}
                            {can_pin.then(|| view! { <button class="li" on:click=move |_| run(Box::pin(async move { c.api().pin(cid, mid, !pinned).await }))><I n="pin" />{if pinned { "Desafixar" } else { "Fixar" }}</button> })}
                            <button class="li" on:click=move |_| { copy_text(&m_copy); c.menu.set(None) }><I n="copy" />"Copiar texto"</button>
                            {can_del.then(|| view! { <button class="li redt" on:click=move |_| run(Box::pin(async move { c.api().delete_msg(cid, mid).await }))><I n="trash" />"Apagar"</button> })}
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
                <div class="sh"><h2>"Nova conversa"</h2><button class="ib" on:click=move |_| c.sheet.set(false) aria-label="Fechar"><I n="close" class="sm" /></button></div>
                <label class="srch"><I n="search" class="sm" /><input placeholder="Buscar pessoa" on:input=move |e| set_q.set(event_target_value(&e)) /></label>
                <div class="mg">{move || format!("Pessoas com chat liberado · {}", c.people.get().len())}</div>
                <div class="scr"><Show when=move || list().is_empty()><p class="hb nada">{move || if q.with(|q| q.is_empty()) { "Ninguém disponível ainda." } else { "Ninguém encontrado." }}</p></Show><div class="card" class:vz=move || list().is_empty()>
                    <For each=list key=|p| p.user.id children=move |p| {
                        let u = p.user.clone();
                        let id = u.id;
                        view! {
                            <button class="li p" on:click=move |_| open_dm_with(c, u.clone())>
                                <Av c=c id=id name=p.user.display_name.clone() size=40 status=true />
                                <span class="n">{p.user.display_name.clone()}<small>{move || if c.online.get().contains(&id) { "online" } else { "offline" }}</small></span>
                                <I n="message" class="mute" />
                            </button>
                        }
                    } />
                </div></div>
                <p class="hb" style="margin-top:10px">"Só aparecem contas ativas e com o chat liberado pelo dono."</p>
            </div>
        </div>
    }
}

/// Um resultado da busca rápida.
#[derive(Clone)]
enum Hit {
    Person(User),
    Chan(Channel),
}

impl PartialEq for Hit {
    fn eq(&self, o: &Hit) -> bool {
        match (self, o) {
            (Hit::Person(a), Hit::Person(b)) => (a.id, &a.display_name) == (b.id, &b.display_name),
            (Hit::Chan(a), Hit::Chan(b)) => (a.id, &a.name) == (b.id, &b.name),
            _ => false,
        }
    }
}

/// Busca de pessoas e canais (Ctrl+K no PC, lupa da capa no celular).
#[component]
fn QuickSearch(c: Ctx) -> impl IntoView {
    let q = RwSignal::new(String::new());
    let at = RwSignal::new(0usize);
    let hits = Memo::new(move |_| {
        let k = search_key(&q.get());
        let has = |t: &str| k.is_empty() || search_key(t).contains(&k);
        let me = c.user.get().map(|u| u.id);
        let mut v: Vec<Hit> = c.channels.get().into_iter().filter(|x| !x.name.starts_with("dm-") && has(&x.name)).map(Hit::Chan).collect();
        v.extend(c.members.get().into_iter().filter(|m| !m.disabled && Some(m.user.id) != me && (has(&m.user.display_name) || has(&m.user.username))).map(|m| Hit::Person(m.user)));
        v.truncate(30);
        v
    });
    let open = move |h: Hit| {
        c.quick.set(false);
        guard(c, move || match h.clone() {
            // quem tem o chat liberado abre a conversa; os outros, o cartão
            Hit::Person(u) if c.people.with_untracked(|v| v.iter().any(|p| p.user.id == u.id)) => open_dm_with(c, u),
            Hit::Person(u) => c.card.set(Some(u.id)),
            Hit::Chan(ch) if ch.kind == ChannelKind::Voice => call::enter(c, ch.id, ch.name),
            Hit::Chan(ch) => { let t = format!("# {}", ch.name); open_channel(c, ch, t, None) }
        })
    };
    let keys = move |e: leptos::ev::KeyboardEvent| {
        let n = hits.with_untracked(|v| v.len());
        match e.key().as_str() {
            "ArrowDown" if n > 0 => { e.prevent_default(); at.update(|a| *a = (*a + 1) % n) }
            "ArrowUp" if n > 0 => { e.prevent_default(); at.update(|a| *a = (*a + n - 1) % n) }
            "Enter" => { e.prevent_default(); if let Some(h) = hits.with_untracked(|v| v.get(at.get_untracked()).cloned()) { open(h) } }
            _ => {}
        }
    };
    focus("quick-q");
    view! {
        <div class="shade qs" on:click=move |_| c.quick.set(false)>
            <div class="sheet" on:click=|e| e.stop_propagation()>
                <div class="grab"></div>
                <label class="srch"><I n="search" class="sm" /><input id="quick-q" autocomplete="off" placeholder="Buscar pessoas e canais" on:keydown=keys on:input=move |e| { q.set(event_target_value(&e)); at.set(0) } /></label>
                <div class="scr">
                    <Show when=move || hits.with(|v| v.is_empty())><p class="hb">"Nada encontrado."</p></Show>
                    {move || hits.get().into_iter().enumerate().map(|(i, h)| { let h2 = h.clone(); view! {
                        <button class="li p" class:sel=move || at.get() == i on:click=move |_| open(h2.clone())>
                            {match h {
                                Hit::Person(u) => view! { <Av c=c id=u.id name=u.display_name.clone() size=32 status=true /><span class="n">{u.display_name}<small>{format!("@{}", u.username)}</small></span> }.into_any(),
                                Hit::Chan(ch) => { let v = ch.kind == ChannelKind::Voice; view! { <span class="ic"><I n=if v { "volume" } else { "hash" } class="sm" /></span><span class="n">{ch.name}<small>{if v { "Canal de voz" } else { "Canal de texto" }}</small></span> }.into_any() }
                            }}
                        </button>
                    } }).collect_view()}
                </div>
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
        <button type="button" class="ib ebtn" class:on=move || open.get() on:click=move |_| open.update(|o| *o = !*o) aria-label="Emoji" title="Emoji"><IOn n="smile" on=open /></button>
        <Show when=move || open.get()>
            <div class="epick">
                {EMOJIS.iter().enumerate().map(|(i, e)| view! {
                    <button type="button" on:click=move |_| on_pick.run(e.to_string()) aria-label=*e title=*e><img src=format!("/app/emoji/e{i:02}.png") alt=*e /></button>
                }).collect_view()}
            </div>
        </Show>
    }
}
