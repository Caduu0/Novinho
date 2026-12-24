//! Administração: Visão geral, Membros (com convites), Cargos, Logs, Servidor e Melhorias.
//! As mesmas rotas e regras do app de PC; Galeria, Lixeira e Saúde do Sistema ficam só no app.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;
use wasm_bindgen::JsCast;

use crate::improve::ImproveTab;
use crate::state::*;
use crate::ui::*;

/// As abas, com os números que o app de PC usa (a ordem e as escondidas ficam guardadas por eles).
/// Convites (2) não é aba: abre pelo botão "Convidar pessoas", em Membros.
const TABS: [(&str, &str, &str, &str); 7] = [
    ("Visão geral", "admin_tab_overview", "eye", "O que está acontecendo no servidor"),
    ("Membros", "admin_tab_members", "users", ""),
    ("Convites", "admin_tab_invites", "plus", ""),
    ("Cargos", "admin_tab_roles", "crown", "Quem pode fazer o quê"),
    ("Logs", "admin_tab_logs", "file-text", "Tudo o que aconteceu, com dia e hora"),
    ("Servidor", "admin_tab_channels", "folder-cog", "Nome, foto, capa e canais"),
    ("Melhorias", "admin_tab_improve", "bulb", "Pedidos de bug e melhoria"),
];

fn allowed(c: Ctx, i: usize) -> bool {
    c.perm("admin_panel") && match i {
        1 => c.perm("admin_tab_members") || c.perm("admin_tab_invites"),
        2 => false,
        _ => c.perm(TABS[i].1),
    }
}

/// A pessoa vê alguma aba do painel?
pub fn any_tab(c: Ctx) -> bool {
    (0..TABS.len()).any(|i| allowed(c, i))
}

/// Clicar na aba já aberta volta para o começo dela; `back` = o que a seta do celular faz dentro da aba;
/// `go` leva a outra aba (atalhos da Visão geral) e `invite` pede a janela de convites aberta.
#[derive(Clone, Copy)]
struct Nav { retab: RwSignal<u32>, back: RwSignal<Option<Callback<()>>>, go: Callback<usize>, invite: RwSignal<bool> }

/// Número guardado no elemento (`attr`) que está debaixo do dedo ou do mouse.
fn under(e: &leptos::ev::PointerEvent, attr: &str) -> Option<Id> {
    let el = web_sys::window()?.document()?.element_from_point(e.client_x() as f32, e.client_y() as f32)?;
    el.closest(&format!("[{attr}]")).ok()??.get_attribute(attr)?.parse().ok()
}

/// Pontinhos de arrastar: funciona igual com o dedo e com o mouse. `drop` recebe (o que foi arrastado, onde soltou).
/// Os logs guardam o nome único; na tela aparece o nome de exibição de quem ainda está no servidor.
fn shown(c: Ctx, username: &str) -> String {
    c.members.with_untracked(|v| v.iter().find(|m| m.user.username == username).map(|m| m.user.display_name.clone())).unwrap_or_else(|| username.to_string())
}

#[component]
fn Grip(id: Id, attr: &'static str, drag: RwSignal<Id>, over: RwSignal<Id>, drop: Callback<(Id, Id)>) -> impl IntoView {
    view! {
        <span class="grip" title="Arraste para mudar a ordem"
            on:pointerdown=move |e| {
                if e.button() != 0 { return }
                e.prevent_default();
                if let Some(el) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) { let _ = el.set_pointer_capture(e.pointer_id()); }
                over.set(id);
                drag.set(id);
            }
            on:pointermove=move |e| if drag.get_untracked() == id { if let Some(o) = under(&e, attr) { if over.get_untracked() != o { over.set(o) } } }
            on:pointerup=move |_| if drag.get_untracked() == id { let o = over.get_untracked(); drag.set(0); if o != id { drop.run((id, o)) } }
            on:pointercancel=move |_| drag.set(0)
            on:click=|e| e.stop_propagation()><I n="grip-dots-vertical" class="sm" /></span>
    }
}

/// Janela por cima da Administração (tela cheia no celular, no meio da tela no PC).
#[component]
fn Dlg(#[prop(into)] title: Signal<String>, #[prop(into)] sub: Signal<String>, close: Callback<()>, children: Children) -> impl IntoView {
    view! {
        <div class="dlg" on:click=move |_| close.run(())>
            <div class="mbox" on:click=|e| e.stop_propagation()>
                <header class="wh"><button type="button" class="ib back" on:click=move |_| close.run(()) aria-label="Voltar"><I n="arrow-left" /></button>
                    <h2>{move || title.get()}<small>{move || sub.get()}</small></h2>
                    <button type="button" class="ib x" on:click=move |_| close.run(()) aria-label="Fechar"><I n="close" class="xs" /></button></header>
                {children()}
            </div>
        </div>
    }
}

/// Pergunta antes de uma ação que não dá para desfazer.
#[component]
pub fn Ask(#[prop(into)] title: String, #[prop(into)] text: String, #[prop(into)] yes: String, #[prop(default = true)] red: bool, on: Callback<bool>) -> impl IntoView {
    view! {
        <div class="mshade top9" on:click=move |e| { e.stop_propagation(); on.run(false) }>
            <div class="modal confirm" on:click=|e| e.stop_propagation()>
                <h3>{title}</h3><p>{text}</p>
                <div class="ufoot"><button type="button" class="btn ghost" on:click=move |_| on.run(false)>"Cancelar"</button><button type="button" class="btn" class:red=red on:click=move |_| on.run(true)>{yes}</button></div>
            </div>
        </div>
    }
}

#[component]
pub fn AdminServer(c: Ctx) -> impl IntoView {
    // ordem e abas escondidas escolhidas pela pessoa (guardadas neste aparelho, como no app de PC)
    let ids = |k: &str| sget(k).unwrap_or_default().split(',').filter_map(|x| x.trim().parse::<usize>().ok()).collect::<Vec<_>>();
    let order = RwSignal::new(ids("admin_tab_order"));
    let hidden = RwSignal::new(ids("admin_tab_hidden"));
    // abas liberadas, na ordem da pessoa, com "aparece?" (se todas estiverem escondidas, mostra todas)
    let prefs = Memo::new(move |_| {
        let mut v: Vec<usize> = Vec::new();
        for i in order.get().into_iter().chain(0..TABS.len()) {
            if i < TABS.len() && !v.contains(&i) && allowed(c, i) { v.push(i) }
        }
        let h = hidden.get();
        let all = v.iter().all(|i| h.contains(i));
        v.into_iter().map(|i| (i, all || !h.contains(&i))).collect::<Vec<_>>()
    });
    let commit = move |list: Vec<(usize, bool)>| {
        let o: Vec<usize> = list.iter().map(|x| x.0).collect();
        let h: Vec<usize> = list.iter().filter(|x| !x.1).map(|x| x.0).collect();
        let j = |v: &[usize]| v.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(",");
        sset("admin_tab_order", &j(&o));
        sset("admin_tab_hidden", &j(&h));
        order.set(o);
        hidden.set(h);
    };
    let first = prefs.get_untracked().into_iter().find(|x| x.1).map(|x| x.0).unwrap_or(0);
    let tab = RwSignal::new(first);
    // se a aba aberta foi escondida, vai para a primeira que aparece
    Effect::new(move |_| {
        let p = prefs.get();
        let t = tab.get_untracked();
        if !p.iter().any(|x| x.0 == t && x.1) { if let Some(f) = p.iter().find(|x| x.1) { tab.set(f.0) } }
    });
    let shown = move || -> Vec<usize> { prefs.get().into_iter().filter(|x| x.1).map(|x| x.0).collect() };
    let tune = RwSignal::new(false);
    let (drag, over) = (RwSignal::new(0 as Id), RwSignal::new(0 as Id));
    // os números das linhas começam em 1 (0 = nada sendo arrastado)
    let drop = Callback::new(move |(a, b): (Id, Id)| {
        let mut l = prefs.get_untracked();
        let at = |l: &[(usize, bool)], id: Id| l.iter().position(|x| x.0 as Id + 1 == id);
        if let (Some(i), Some(j)) = (at(&l, a), at(&l, b)) { let t = l.remove(i); l.insert(j, t); commit(l) }
    });
    let flip = move |i: usize| {
        let mut l = prefs.get_untracked();
        let others = l.iter().filter(|x| x.0 != i && x.1).count();
        let Some(x) = l.iter_mut().find(|x| x.0 == i) else { return };
        if x.1 && others == 0 { return } // sempre sobra pelo menos uma aba
        x.1 = !x.1;
        commit(l);
    };
    let reset = move |_| {
        sset("admin_tab_order", "");
        sset("admin_tab_hidden", "");
        order.set(vec![]);
        hidden.set(vec![]);
    };
    // só refaz a aba quando ela muda ou o acesso muda de verdade: recarregar permissões não fecha janelas abertas
    let cur = Memo::new(move |_| { let t = tab.get(); (t, allowed(c, t)) });
    let retab = RwSignal::new(0u32);
    let back = RwSignal::new(None::<Callback<()>>);
    let go = Callback::new(move |i: usize| guard(c, move || { if tab.get_untracked() != i { back.set(None); tab.set(i) } retab.update(|n| *n += 1) }));
    provide_context(Nav { retab, back, go, invite: RwSignal::new(false) });
    let sub = Signal::derive(move || if tab.get() == 1 { crate::home::count_line(c) } else { TABS[tab.get()].3.to_string() });
    let on_back = Callback::new(move |_| match back.get_untracked() { Some(b) => b.run(()), None => guard(c, move || c.screen.set(Screen::Settings)) });
    view! {
        <WinHead c=c title="Administração" sub=sub back=on_back><button type="button" class="ib orgm" on:click=move |_| tune.set(true) aria-label="Organizar abas"><I n="sliders" class="sm" /></button></WinHead>
        <nav class="tabs">
            <For each=shown key=|i| *i children=move |i| view! {
                <button type="button" class:on=move || tab.get() == i on:click=move |_| go.run(i)><IOn n=TABS[i].2 on=Signal::derive(move || tab.get() == i) class="sm" />{TABS[i].0}</button>
            } />
            <button type="button" class="org" on:click=move |_| tune.set(true) aria-label="Organizar abas" title="Organizar abas"><I n="sliders" class="sm" /></button>
        </nav>
        {move || { let (t, ok) = cur.get(); if !ok { view! { <div class="wc"><p class="hb">"Você não tem acesso a esta aba."</p></div> }.into_any() } else { match t {
            0 => view! { <Overview c=c /> }.into_any(),
            1 => view! { <MembersTab c=c /> }.into_any(),
            3 => view! { <RolesTab c=c /> }.into_any(),
            4 => view! { <LogsTab c=c /> }.into_any(),
            5 => view! { <ServerTab c=c /> }.into_any(),
            _ => view! { <ImproveTab c=c /> }.into_any(),
        } } }}
        <Show when=move || tune.get()>
            <div class="pop" on:click=move |_| tune.set(false)><div class="sheet" on:click=|e| e.stop_propagation()>
                <div class="grab"></div>
                <h2>"Organizar abas"</h2>
                <p class="hb">"Arraste para mudar a ordem. Desligue para esconder."</p>
                <div class="card">
                    <For each=move || prefs.get() key=|x| *x children=move |(i, on)| { let k = i as Id + 1; view! {
                        <div class="li" data-tab=k class:drag=move || drag.get() == k class:ov=move || drag.get() != 0 && drag.get() != k && over.get() == k>
                            <Grip id=k attr="data-tab" drag=drag over=over drop=drop /><I n=TABS[i].2 class="sm" /><span class="f1">{TABS[i].0}</span>
                            <button type="button" class="sw" class:on=on on:click=move |_| flip(i) aria-label=TABS[i].0></button>
                        </div>
                    } } />
                </div>
                <div class="rt"><button type="button" class="sbt" on:click=reset>"Restaurar padrão"</button></div>
            </div></div>
        </Show>
    }
}

/// Recarrega a aba sempre que chega um aviso em tempo real que mexe nos dados do painel
/// (igual ao app de PC: quem tem o painel aberto vê na hora o que outro admin mudou).
fn on_tick(c: Ctx, f: impl Fn() + 'static) {
    let first = std::cell::Cell::new(true);
    Effect::new(move |_| {
        c.admin_tick.track();
        if first.replace(false) {
            return;
        }
        f();
    });
}

/// Um aviso do quadro "Precisa da sua atenção": ícone, vermelho?, negrito, resto, botão e para onde vai.
type Attn = (&'static str, bool, String, String, &'static str, usize);

/// O que precisa de atenção (mesma regra do app de PC): só o que o cargo pode ver.
async fn attention(c: Ctx) -> Vec<Attn> {
    let now = now() as i64;
    let day = 24 * 3600 * 1000;
    let mut out = Vec::new();
    if c.perm_now("admin_tab_invites") {
        if let Ok(l) = c.api().invites(false).await {
            let soon: Vec<_> = l.iter().filter(|i| i.expires_at.is_some_and(|t| t > now && t - now <= day)).collect();
            match soon.len() {
                0 => {}
                1 => out.push(("mail", false, format!("Convite {}", soon[0].code), "vence nas próximas 24 horas".into(), "Ver", 2)),
                n => out.push(("mail", false, format!("{n} convites"), "vencem nas próximas 24 horas".into(), "Ver", 2)),
            }
        }
    }
    if c.perm_now("admin_tab_improve") {
        if let Ok(l) = c.api().improvements().await {
            let open: Vec<_> = l.items.iter().filter(|i| i.batch.is_none()).collect();
            if !open.is_empty() {
                let rest = match open.iter().filter(|i| i.kind.starts_with("bug")).count() {
                    0 => "em Melhorias".to_string(),
                    1 => "em Melhorias, 1 é bug".into(),
                    n => format!("em Melhorias, {n} são bugs"),
                };
                out.push(("bulb", false, if open.len() == 1 { "1 pedido aberto".into() } else { format!("{} pedidos abertos", open.len()) }, rest, "Abrir", 6));
            }
        }
    }
    if c.perm_now("admin_tab_logs") {
        if let Ok(l) = c.api().logs("", "login_fail", "", None).await {
            let bad: Vec<_> = l.iter().filter(|e| now - e.ts <= day && e.detail == "senha incorreta").collect();
            if !bad.is_empty() {
                let mut who: Vec<&str> = bad.iter().map(|e| e.target.as_str()).collect();
                who.sort();
                who.dedup();
                let rest = if who.len() == 1 { format!("na conta de {} nas últimas 24 horas", who[0]) } else { format!("em {} contas nas últimas 24 horas", who.len()) };
                out.push(("lock", true, if bad.len() == 1 { "1 senha errada".into() } else { format!("{} senhas erradas", bad.len()) }, rest, "Ver logs", 4));
            }
        }
    }
    out
}

/// Pessoa pelo nome que aparece no log (apelido ou usuário).
fn by_name(c: Ctx, name: &str) -> Option<Id> {
    c.members.with(|m| m.iter().find(|m| m.user.display_name == name || m.user.username == name).map(|m| m.user.id))
}

fn lower_first(s: &str) -> String {
    let mut ch = s.chars();
    ch.next().map(|f| f.to_lowercase().collect::<String>() + ch.as_str()).unwrap_or_default()
}

fn uptime(s: i64) -> String {
    match s {
        s if s >= 172_800 => format!("há {} dias", s / 86_400),
        s if s >= 86_400 => "há 1 dia".into(),
        s if s >= 3600 => format!("há {} h", s / 3600),
        s => format!("há {} min", (s / 60).max(1)),
    }
}

/// Visão geral: números do servidor, o que precisa de atenção e a atividade recente.
#[component]
fn Overview(c: Ctx) -> impl IntoView {
    let nav = expect_context::<Nav>();
    let o = RwSignal::new(None::<novinho_proto::Overview>);
    let attn = RwSignal::new(None::<Vec<Attn>>);
    let recent = RwSignal::new(Vec::<AuditEntry>::new());
    let health = RwSignal::new(None::<SystemHealth>);
    let can_logs = c.perm_now("admin_tab_logs");
    let load = move || spawn_local(async move {
        match c.api().overview().await {
            Ok(v) => { let _ = o.try_set(Some(v)); }
            Err(e) => return c.fail(e),
        }
        let _ = attn.try_set(Some(attention(c).await));
        if can_logs { if let Ok(l) = c.api().logs("activity", "", "", None).await { let _ = recent.try_set(l.into_iter().take(4).collect()); } }
        if c.perm_now("admin_tab_health") { if let Ok(h) = c.api().health().await { let _ = health.try_set(Some(h)); } }
    });
    load();
    on_tick(c, load);
    let n = move |f: fn(&novinho_proto::Overview) -> i64| move || o.get().map(|v| thousands(f(&v))).unwrap_or_else(|| "…".into());
    let rooms = move || {
        let mut r: Vec<Id> = c.vstates.get().iter().map(|v| v.channel_id).collect();
        r.sort_unstable();
        r.dedup();
        match r.len() {
            0 => "Ninguém em call".to_string(),
            1 => c.channels.get().iter().find(|x| x.id == r[0]).map(|x| x.name.clone()).unwrap_or_default(),
            n => format!("em {n} salas"),
        }
    };
    view! {
        <div class="wc">
            <div class="k4">
                <Kc icon="users" l="Membros" n=Signal::derive(n(|v| v.users)) s=Signal::derive(move || format!("{} online agora", o.get().map(|v| v.online).unwrap_or(0))) green=true />
                <Kc icon="message" l="Mensagens" n=Signal::derive(n(|v| v.messages)) s="no total" />
                <Kc icon="headphones" l="Em call agora" n=Signal::derive(move || c.vstates.with(|v| v.len()).to_string()) s=Signal::derive(rooms) />
                <Kc icon="mail" l="Convites ativos" n=Signal::derive(n(|v| v.invites)) s="prontos para usar" />
            </div>
            <div class="pc2">
                <div class="bx">
                    <div class="bh"><span class="ic r"><I n="bell" class="sm" /></span>"Precisa da sua atenção"{move || attn.get().filter(|a| !a.is_empty()).map(|a| view! { <span class="badge">{a.len()}</span> })}</div>
                    {move || attn.get().map(|a| if a.is_empty() { view! { <p class="hb">"Tudo certo por aqui."</p> }.into_any() } else {
                        a.into_iter().map(|(ic, red, b, rest, act, to)| view! {
                            <div class="at1"><span class="ic" class:r=red><I n=ic class="sm" /></span><span><b>{b}</b>" "{rest}</span>
                                <button type="button" class="lk" on:click=move |_| if to == 2 { nav.invite.set(true); nav.go.run(1) } else { nav.go.run(to) }>{act}</button></div>
                        }).collect_view().into_any()
                    })}
                </div>
                {can_logs.then(|| view! {
                    <div class="bx">
                        <div class="bh"><span class="ic"><I n="bolt" class="sm" /></span>"Atividade recente"<button type="button" class="lk" on:click=move |_| nav.go.run(4)>"Ver logs"</button></div>
                        {move || recent.with(|v| v.is_empty()).then(|| view! { <p class="hb">"Nada por aqui ainda."</p> })}
                        {move || recent.get().into_iter().map(|e| {
                            let (t, _) = crate::logtext::describe_log(&e.action, &e.target, &e.detail);
                            let when = ago(now() as i64 - e.ts).replace("há ", "").replace("agora pouco", "agora").replace("agora há pouco", "agora");
                            view! { <div class="at1"><Who c=c name=e.actor_name.clone() size=30 /><span><b>{shown(c, &e.actor_name)}</b>" "{lower_first(&t)}</span><time>{when}</time></div> }
                        }).collect_view()}
                    </div>
                })}
            </div>
            {move || health.get().map(|h| {
                let (d, t) = (h.backup_short(), h.backup_ok);
                view! {
                    <div class="k4 b">
                        <Kc icon="folder" l="Armazenamento" n=bytes(h.db_bytes) s=format!("no banco, {} tabelas", h.db_tables) />
                        <Kc icon="signal" l="Servidor" n="No ar" s=uptime(h.uptime_s) green=true />
                        <Kc icon="shield" l="Último backup" n=if t { "Em dia" } else { "Atenção" } s=d green=t />
                        <Kc icon="gear" l="Versão" n=h.version.clone() s="do sistema" />
                    </div>
                }
            })}
        </div>
    }
}

/// Foto de quem fez a ação (ou um ícone, se a pessoa não está mais no servidor).
#[component]
fn Who(c: Ctx, name: String, size: u32) -> impl IntoView {
    match untrack(|| by_name(c, &name)) {
        Some(id) => view! { <Av c=c id=id name=name size=size /> }.into_any(),
        None => view! { <span class="ic"><I n="id" class="sm" /></span> }.into_any(),
    }
}

/// Quadrinho de número da Visão geral.
#[component]
fn Kc(icon: &'static str, l: &'static str, #[prop(into)] n: Signal<String>, #[prop(into)] s: Signal<String>, #[prop(optional)] green: bool) -> impl IntoView {
    view! { <div class="kc"><div class="l"><span class="ic"><I n=icon class="sm" /></span>{l}</div><div class="n">{move || n.get()}</div><div class="s" class:green=green>{move || s.get()}</div></div> }
}

/// Servidor: Geral (nome, foto e capa) e Canais.
#[component]
fn ServerTab(c: Ctx) -> impl IntoView {
    let sub = RwSignal::new(0usize);
    let seg = move || view! { <Seg opts=opts(["Geral", "Canais"]) v=sub on=Callback::new(move |i| guard(c, move || sub.set(i))) /> };
    view! {
        {move || if sub.get() == 0 { view! { <General c=c><div class="sgw">{seg()}</div></General> }.into_any() } else { view! { <div class="wc">{seg()}<ChannelsTab c=c /></div> }.into_any() }}
    }
}

#[component]
fn General(c: Ctx, children: Children) -> impl IntoView {
    let name = RwSignal::new(c.guild.get_untracked().map(|g| g.name).unwrap_or_default());
    track_dirty(c, move || c.guild.get().is_some_and(|g| name.get().trim() != g.name.trim()));
    let change = move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        spawn_local(async move {
            crate::crop::pick_crop(c, format!("{}/guilds/{}/icon", c.base_url(), g.id), crate::crop::Shape::Server, Callback::new(|_| {})).await;
        });
    };
    let change_banner = move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        spawn_local(async move {
            crate::crop::pick_crop(c, format!("{}/guilds/{}/banner", c.base_url(), g.id), crate::crop::Shape::Banner, Callback::new(|_| {})).await;
        });
    };
    let remove_banner = move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        spawn_local(async move {
            match c.api().delete_guild_banner(g.id).await {
                Ok(_) => c.ok("Capa removida."),
                Err(e) => c.fail(e),
            }
        });
    };
    let remove_icon = move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        spawn_local(async move {
            match c.api().delete_guild_icon(g.id).await {
                Ok(g) => { c.guild.set(Some(g)); c.ok("Foto removida.") }
                Err(e) => c.fail(e),
            }
        });
    };
    let save = Callback::new(move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        spawn_local(async move {
            match c.api().rename_guild(g.id, name.get_untracked().trim()).await {
                Ok(g) => {
                    c.guild.set(Some(g));
                    c.ok("Nome salvo.");
                }
                Err(e) => c.fail(e),
            }
        });
    });
    let undo = Callback::new(move |_| name.set(c.guild.get_untracked().map(|g| g.name).unwrap_or_default()));
    let can = move || c.perm("edit_server");
    view! {
        <div class="wc">
            {children()}
            <div class="wper">
                <div>
                    <Bx c=c t="Nome do servidor"><div class="fld"><input aria-label="Nome do servidor" prop:disabled=move || !can() prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></div></Bx>
                    <Bx c=c t="Foto do servidor" d="Aparece na barra da esquerda e sobre a capa. PNG, JPG, GIF ou SVG.">
                        <div class="row rwp"><GuildIcon c=c size=66 />
                            <Show when=can><button type="button" class="sbt" on:click=change><I n="image-add" class="xs" />"Trocar foto"</button>
                                <Show when=move || c.guild.get().is_some_and(|g| g.icon_at != 0)><button type="button" class="sbt r" on:click=remove_icon><I n="trash" class="xs" />"Remover"</button></Show></Show></div></Bx>
                    <Bx c=c t="Capa do servidor" d="A imagem no topo da lista de canais. Sem capa, fica o degradê da cor principal. Tamanho ideal: 960 × 320.">
                        <div class="capp"><GuildBanner c=c /></div>
                        <Show when=can><div class="row rwp"><button type="button" class="sbt" on:click=change_banner><I n="image-add" class="xs" />"Trocar capa"</button>
                            <Show when=move || c.guild.get().is_some_and(|g| g.banner_at != 0)><button type="button" class="sbt r" on:click=remove_banner><I n="trash" class="xs" />"Remover"</button></Show></div></Show></Bx>
                </div>
                <div class="pvw"><span class="lbx">"Como fica para todo mundo"</span>
                    <div class="bx pvs">
                        <div class="cover"><GuildBanner c=c /><div class="ct"><GuildIcon c=c size=42 /><span><b>{move || name.get()}</b><small>{move || crate::home::count_line(c)}</small></span></div></div>
                        <div class="pvl">{move || { let mut v: Vec<Channel> = c.channels.get().into_iter().filter(|x| !x.name.starts_with("dm-")).collect(); v.sort_by_key(|x| (x.kind != ChannelKind::Text, x.position)); v.into_iter().take(4).enumerate().map(|(i, x)| view! {
                            <div class="ch" class:sel={i == 0}><I n=if x.kind == ChannelKind::Text { "hash" } else { "volume" } class="sm" />{x.name}</div>
                        }).collect_view() }}</div>
                    </div>
                </div>
            </div>
        </div>
        <SaveBar c=c on_undo=undo on_save=save />
    }
}

/// Canais e categorias: criar, renomear, apagar e arrastar para mudar a ordem ou a categoria.
#[component]
fn ChannelsTab(c: Ctx) -> impl IntoView {
    let new_name = RwSignal::new(String::new());
    let new_kind = RwSignal::new(0usize);
    // o que está sendo renomeado (canal positivo, categoria negativa) e o texto
    let edit = RwSignal::new(0 as Id);
    let text = RwSignal::new(String::new());
    // apagar: (é categoria?, número, nome)
    let ask = RwSignal::new(None::<(bool, Id, String)>);
    let (drag, over) = (RwSignal::new(0 as Id), RwSignal::new(0 as Id));
    let after = move |r: Result<(), String>| async move { match r { Ok(_) => load_channels(c).await, Err(e) => c.fail(e) } };
    // Alvos: canal = o próprio número; categoria = número negativo; "sem categoria" = -1
    let cat_of = |id: Id| if id == -1 { None } else { Some(-id) };
    let drop = Callback::new(move |(a, b): (Id, Id)| {
        let all = c.channels.get_untracked();
        if a < 0 {
            // categoria: vai para o lugar da categoria onde soltou (ou a do canal onde soltou)
            let to = if b < 0 { cat_of(b) } else { all.iter().find(|x| x.id == b).and_then(|x| x.category_id) };
            let mut k = c.cats.get_untracked();
            k.sort_by_key(|x| (x.position, x.id));
            let Some(pos) = to.and_then(|t| k.iter().position(|x| x.id == t)) else { return };
            spawn_local(async move { after(c.api().move_category(-a, pos as i32).await).await });
            return;
        }
        let sorted = |cat: Option<Id>| { let mut v: Vec<&Channel> = all.iter().filter(|x| x.category_id == cat && !x.name.starts_with("dm-")).collect(); v.sort_by_key(|x| (x.position, x.id)); v };
        let (cat, pos) = if b < 0 {
            // soltou no título da categoria: vai para o começo dela
            (cat_of(b), 0)
        } else {
            let Some(t) = all.iter().find(|x| x.id == b) else { return };
            // o servidor tira o canal da lista e o põe nesta posição
            (t.category_id, sorted(t.category_id).iter().position(|x| x.id == b).unwrap_or(0))
        };
        spawn_local(async move { after(c.api().move_channel(a, cat, pos as i32).await).await });
    });
    let rename = move || {
        let (id, n) = (edit.get_untracked(), text.get_untracked().trim().to_string());
        if id == 0 { return }
        edit.set(0);
        let old = if id > 0 { c.channels.get_untracked().into_iter().find(|x| x.id == id).map(|x| x.name) } else { c.cats.get_untracked().into_iter().find(|x| x.id == -id).map(|x| x.name) };
        if n.is_empty() || old.as_deref() == Some(n.as_str()) { return }
        spawn_local(async move {
            after(if id > 0 { c.api().rename_channel(id, &n).await.map(|_| ()) } else { c.api().rename_category(-id, &n).await.map(|_| ()) }).await
        });
    };
    let start = move |id: Id, name: String| { text.set(name); edit.set(id); spawn_local(async move { gloo_timers::future::TimeoutFuture::new(30).await; focus("cn-edit") }) };
    // nome da linha: texto ou, ao tocar no lápis, um campo
    let label = move |id: Id, name: String, small: Signal<String>| view! {
        <span class="who">{move || if edit.get() == id { view! {
            <input id="cn-edit" class="cne" prop:value=move || text.get() on:input=move |e| text.set(event_target_value(&e))
                on:keydown=move |e| match e.key().as_str() { "Enter" => { e.prevent_default(); rename() } "Escape" => { e.prevent_default(); edit.set(0) } _ => {} } on:blur=move |_| rename() />
        }.into_any() } else { view! { <b>{name.clone()}</b>{move || Some(small.get()).filter(|s| !s.is_empty()).map(|s| view! { <small>{s}</small> })} }.into_any() }}</span>
    };
    let section = move |cat: Option<(Id, String)>| {
        let kid = cat.as_ref().map(|k| k.0);
        let me = kid.map(|k| -k).unwrap_or(-1);
        let list = move || { let mut v = c.channels.get().into_iter().filter(|x| x.category_id == kid && !x.name.starts_with("dm-")).collect::<Vec<_>>(); v.sort_by_key(|x| (x.position, x.id)); v };
        let count = Signal::derive(move || match list().len() { 0 => "Vazia: arraste um canal para cá".to_string(), 1 => "1 canal".into(), n => format!("{n} canais") });
        let has = cat.is_some();
        let title = cat.map(|k| k.1).unwrap_or_else(|| "Sem categoria".into());
        let (t1, t2) = (title.clone(), title.clone());
        view! {
            // "Sem categoria" só aparece quando há algum canal solto (ou para soltar um lá)
            <Show when=move || { has || !list().is_empty() || drag.get() > 0 }>
            {let (title, t1, t2) = (title.clone(), t1.clone(), t2.clone()); view! {
            <div class="tb">
                <div class="rw1 cnl hd1" data-cn=me class:ov=move || drag.get() != 0 && drag.get() != me && over.get() == me class:drag=move || drag.get() == me>
                    {has.then(|| view! { <Grip id=me attr="data-cn" drag=drag over=over drop=drop /> })}
                    {label(me, title, count)}
                    {has.then(|| view! {
                        <button type="button" class="ib" on:click=move |_| start(me, t1.clone()) aria-label="Renomear categoria" title="Renomear"><I n="pencil" class="sm" /></button>
                        <button type="button" class="ib" on:click=move |_| ask.set(Some((true, -me, t2.clone()))) aria-label="Apagar categoria" title="Apagar"><I n="trash" class="sm" /></button>
                    })}
                </div>
                <For each=list key=|ch| (ch.id, ch.name.clone(), ch.position) children=move |ch| {
                    let id = ch.id;
                    let voice = ch.kind != ChannelKind::Text;
                    let small = Signal::derive(move || match c.vstates.with(|v| v.iter().filter(|s| s.channel_id == id).count()) { 0 => String::new(), 1 => "1 pessoa agora".into(), n => format!("{n} pessoas agora") });
                    let (n1, n2) = (ch.name.clone(), ch.name.clone());
                    view! {
                        <div class="rw1 cnl" data-cn=id class:ov=move || drag.get() != 0 && drag.get() != id && over.get() == id class:drag=move || drag.get() == id>
                            <Grip id=id attr="data-cn" drag=drag over=over drop=drop /><I n=if voice { "volume" } else { "hash" } class="sm" />
                            {label(id, ch.name.clone(), small)}
                            <button type="button" class="ib" on:click=move |_| start(id, n1.clone()) aria-label="Renomear canal" title="Renomear"><I n="pencil" class="sm" /></button>
                            <button type="button" class="ib" on:click=move |_| ask.set(Some((false, id, n2.clone()))) aria-label="Apagar canal" title="Apagar"><I n="trash" class="sm" /></button>
                        </div>
                    }
                } />
            </div>
            }}
            </Show>
        }
    };
    let create = move || {
        let Some(g) = c.guild.get_untracked() else { return };
        let n = new_name.get_untracked().trim().to_string();
        if n.is_empty() { return }
        let k = new_kind.get_untracked();
        spawn_local(async move {
            let r = match k {
                2 => c.api().create_category(g.id, &n).await.map(|_| ()),
                1 => c.api().create_channel(g.id, &n, ChannelKind::Voice).await.map(|_| ()),
                _ => c.api().create_channel(g.id, &n, ChannelKind::Text).await.map(|_| ()),
            };
            if r.is_ok() { new_name.set(String::new()) }
            after(r).await
        });
    };
    view! {
        <Show when=move || c.perm("manage_channels") fallback=|| view! { <p class="hb">"Você não tem permissão para editar canais."</p> }>
            <div class="bx mk">
                <Seg opts=opts(["Texto", "Voz", "Categoria"]) v=new_kind on=Callback::new(move |i| new_kind.set(i)) />
                <div class="row f1"><div class="fld f1"><I n="hash" class="sm" />
                    <input placeholder=move || if new_kind.get() == 2 { "Nome da nova categoria" } else { "Nome do novo canal" } prop:value=move || new_name.get() on:input=move |e| new_name.set(event_target_value(&e)) on:keydown=move |e| if e.key() == "Enter" { create() } /></div>
                    <button type="button" class="sbt y" on:click=move |_| create()><I n="plus" class="xs" />"Criar"</button></div>
            </div>
            {section(None)}
            <For each=move || { let mut k = c.cats.get(); k.sort_by_key(|x| (x.position, x.id)); k } key=|k| (k.id, k.name.clone()) children=move |k| section(Some((k.id, k.name))) />
            <p class="hb">"Arraste pelos pontinhos para mudar a ordem ou levar um canal para outra categoria."</p>
        </Show>
        {move || ask.get().map(|(is_cat, id, n)| view! {
            <Ask title=if is_cat { "Apagar categoria" } else { "Apagar canal" }
                text=if is_cat { format!("Apagar a categoria \"{n}\"? Os canais dentro dela são apagados junto, com todas as mensagens. Para manter os canais, arraste-os para fora antes. Não dá para desfazer.") } else { format!("Apagar o canal \"{n}\"? As mensagens dele somem. Não dá para desfazer.") }
                yes="Apagar" on=Callback::new(move |y: bool| { ask.set(None); if y { spawn_local(async move { after(if is_cat { c.api().delete_category(id).await.map(|_| ()) } else { c.api().delete_channel(id).await }).await }) } }) />
        })}
    }
}

/// Cargos: a lista (arraste para mudar a ordem) e o editor. No PC ficam lado a lado.
#[component]
fn RolesTab(c: Ctx) -> impl IntoView {
    let nav = expect_context::<Nav>();
    let open = RwSignal::new(0 as Id); // cargo aberto (-1 = novo)
    let name = RwSignal::new(String::new());
    let color = RwSignal::new("#6366f1".to_string());
    let sep = RwSignal::new(false);
    let men = RwSignal::new(false);
    let perms = RwSignal::new(Vec::<String>::new());
    let rtab = RwSignal::new(0usize);
    let base = RwSignal::new(String::new());
    // o cargo Dono: só o Dono supremo mexe nas permissões dele
    let locked = move || base.get() == "owner" && !c.crown.get().is_some_and(|k| c.user.get().is_some_and(|u| u.id == k.user_id));
    // como o cargo estava ao abrir: serve para saber se há alteração não salva
    let orig = RwSignal::new((String::new(), String::new(), false, false, Vec::<String>::new()));
    let snap = move || { let mut p = perms.get(); p.sort(); (name.get(), color.get(), sep.get(), men.get(), p) };
    track_dirty(c, move || open.get() != 0 && snap() != orig.get());
    {
        let n = nav.retab;
        let first = std::cell::Cell::new(true);
        Effect::new(move |_| { n.track(); if !first.replace(false) { open.set(0) } });
    }
    let edit = move |r: Option<RoleDef>| {
        rtab.set(0);
        base.set(r.as_ref().map(|r| r.base.clone()).unwrap_or_default());
        match r {
            Some(r) => { open.set(r.id); name.set(r.name); color.set(r.color); sep.set(r.separate); men.set(r.mentionable); perms.set(r.perms) }
            None => { open.set(-1); name.set(String::new()); color.set("#6366f1".into()); sep.set(false); men.set(false); perms.set(vec!["admin_tab_overview".into()]) }
        }
        orig.set(snap_now(name, color, sep, men, perms));
    };
    let save = Callback::new(move |_: ()| {
        let id = open.get_untracked();
        let req = RoleReq { name: name.get_untracked().trim().to_string(), color: Some(color.get_untracked()), perms: perms.get_untracked(), separate: Some(sep.get_untracked()), mentionable: Some(men.get_untracked()) };
        if req.name.is_empty() { return c.fail("Dê um nome ao cargo.".to_string()) }
        spawn_local(async move {
            match c.api().role_save(if id > 0 { Some(id) } else { None }, &req).await {
                Ok(r) => { load_members(c).await; c.ok("Cargo salvo."); c.dirty.set(false); edit(Some(r)) }
                Err(e) => c.fail(e),
            }
        });
    });
    let del = Callback::new(move |_: ()| {
        let id = open.get_untracked();
        spawn_local(async move {
            match c.api().role_delete(id).await { Ok(_) => { open.set(0); load_members(c).await } Err(e) => c.fail(e) }
        });
    });
    let undo = Callback::new(move |_: ()| {
        let (n, k, s, m, p) = orig.get_untracked();
        name.set(n); color.set(k); sep.set(s); men.set(m); perms.set(p);
    });
    // no PC já abre um cargo ao lado da lista; no celular a seta volta para a lista
    Effect::new(move |_| if open.get() == 0 && wide() { if let Some(r) = sorted_roles(c).into_iter().next() { edit(Some(r)) } });
    Effect::new(move |_| { let o = open.get() != 0 && !wide(); nav.back.set(o.then(|| Callback::new(move |_| guard(c, move || open.set(0))))) });
    let q = RwSignal::new(String::new());
    let (drag, over) = (RwSignal::new(0 as Id), RwSignal::new(0 as Id));
    // só se mexe em cargos abaixo do seu mais alto (o Dono supremo mexe em todos)
    let rank = Memo::new(move |_| {
        let Some(me) = c.user.get() else { return i32::MAX };
        if c.crown.get().is_some_and(|k| k.user_id == me.id) { return -1 }
        crate::profile::my_roles(c, me.id).iter().map(|r| r.position).min().unwrap_or(i32::MAX)
    });
    let drop = Callback::new(move |(a, b): (Id, Id)| {
        let mut l = untrack(|| sorted_roles(c));
        let (Some(i), Some(j)) = (l.iter().position(|r| r.id == a), l.iter().position(|r| r.id == b)) else { return };
        if l[j].position <= rank.get_untracked() { return c.fail("Você só pode mudar a ordem dos cargos abaixo do seu.") }
        let r = l.remove(i);
        l.insert(j, r);
        spawn_local(async move { match c.api().role_order(l.into_iter().map(|r| r.id).collect()).await { Ok(_) => load_members(c).await, Err(e) => { c.fail(e); load_members(c).await } } });
    });
    let ask = RwSignal::new(false);
    let row = move |p: Perm, sub: bool| {
        let (k, l) = (p.as_str().to_string(), p.label());
        let k2 = k.clone();
        view! {
            <div class="tr" class:psub=sub><span>{l}{perm_hint(p).map(|h| view! { <small>{h}</small> })}</span>
                <button type="button" class="sw" class:on=move || perms.get().contains(&k) aria-label=l disabled=locked
                    on:click=move |_| perms.update(|v| {
                        if let Some(i) = v.iter().position(|x| *x == k2) { v.remove(i); } else {
                            v.push(k2.clone());
                            // ligar o painel já libera a Visão geral (dá para desmarcar depois)
                            if p == Perm::AdminPanel && !v.iter().any(|x| x == "admin_tab_overview") { v.push("admin_tab_overview".into()) }
                        }
                    })></button></div>
        }
    };
    view! {
        <div class="wc">
            <div class="two" class:open=move || open.get() != 0>
                <div class="cgl">
                    <label class="fld"><I n="search" class="sm" /><input placeholder="Buscar cargo" on:input=move |e| q.set(event_target_value(&e).to_lowercase()) /></label>
                    <div class="bx cgs">
                        <For each=move || { let q = q.get(); sorted_roles(c).into_iter().filter(|r| q.is_empty() || r.name.to_lowercase().contains(&q)).collect::<Vec<_>>() }
                            key=|r| (r.id, r.name.clone(), r.color.clone(), r.members, r.position, r.is_default) children=move |r| {
                            let (rid, pos) = (r.id, r.position);
                            view! {
                                <div class="cg" role="button" tabindex="0" data-cg=rid class:on=move || open.get() == rid class:drag=move || drag.get() == rid class:ov=move || drag.get() != 0 && drag.get() != rid && over.get() == rid
                                    // pega o cargo como está agora (a linha não é refeita quando só as permissões mudam)
                                    on:click=move |_| if open.get_untracked() != rid { guard(c, move || edit(c.roles.get_untracked().into_iter().find(|x| x.id == rid))) }
                                    on:keydown=move |e| if e.key() == "Enter" { guard(c, move || edit(c.roles.get_untracked().into_iter().find(|x| x.id == rid))) }>
                                    {move || if rank.get() < pos && q.get().is_empty() { view! { <Grip id=rid attr="data-cg" drag=drag over=over drop=drop /> }.into_any() } else { view! { <span class="grip no"></span> }.into_any() }}
                                    <i style=format!("--c:{}", if r.color.is_empty() { "var(--mute)" } else { &r.color })></i><b>{r.name.clone()}</b>
                                    <small>{format!("{}{}", r.members, if r.is_default { " · padrão" } else { "" })}</small></div>
                            }
                        } />
                    </div>
                    <button type="button" class="btn cgn" on:click=move |_| guard(c, move || edit(None))><I n="plus" class="sm" />"Criar cargo"</button>
                    <p class="hb cgh">"Toque num cargo para mudar nome, cor e permissões. Arraste pelos pontinhos para mudar a ordem."</p>
                </div>
                <div class="edt">
                    <div class="bx"><div class="hrow">
                        <div><label class="lbx" for="rl-name">"Nome do cargo"</label><div class="fld"><input id="rl-name" placeholder="Ex.: Amigo" prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></div></div>
                        <div class="hc"><span class="lbx">"Cor"</span><ColorPick v=color compact=true /></div></div></div>
                    <div class="bx t">
                        <SwRow t="Mostrar separado na lista de membros" d="Quem tem o cargo aparece num grupo próprio." on=sep />
                        <SwRow t="Permitir mencionar este cargo" d="Qualquer pessoa pode escrever @cargo para chamar todos." on=men />
                    </div>
                    <Seg opts=opts(["Gerais", "VIP", "Administrativas"]) v=rtab on=Callback::new(move |i| rtab.set(i)) />
                    <Show when=locked><p class="hb">"Só o Dono supremo muda as permissões do cargo Dono."</p></Show>
                    <div class="bx t">
                        {move || { let t = [1u8, 3, 2][rtab.get().min(2)]; view! {
                            {(t == 2).then(|| view! {
                                {row(Perm::AdminPanel, false)}
                                // as abas do painel só aparecem com "Ver o painel de administração" ligado
                                <Show when=move || perms.with(|v| v.iter().any(|x| x == "admin_panel"))>
                                    {Perm::ALL.into_iter().filter(|p| p.is_tab()).map(|p| row(p, true)).collect_view()}
                                </Show>
                            })}
                            {Perm::ALL.into_iter().filter(move |p| *p != Perm::AdminPanel && !p.is_tab() && perm_group(*p) == t).map(|p| row(p, false)).collect_view()}
                        } }}
                    </div>
                    <Show when=move || { open.get() > 3 }><button type="button" class="sbt r sfs" on:click=move |_| ask.set(true)><I n="trash" class="xs" />"Apagar cargo"</button></Show>
                </div>
            </div>
        </div>
        <SaveBar c=c on_undo=undo on_save=save />
        <Show when=move || ask.get()>
            <Ask title="Apagar cargo" text=format!("Apagar o cargo \"{}\"? Quem tem este cargo perde as permissões dele. Não dá para desfazer.", orig.get_untracked().0) yes="Apagar" on=Callback::new(move |y| { ask.set(false); if y { c.dirty.set(false); del.run(()) } }) />
        </Show>
    }
}

fn sorted_roles(c: Ctx) -> Vec<RoleDef> {
    let mut r = c.roles.get();
    r.sort_by_key(|x| (x.position, x.id));
    r
}

/// Uma frase para as permissões cujo nome sozinho não diz tudo.
fn perm_hint(p: Perm) -> Option<&'static str> {
    Some(match p {
        Perm::VipThemes => "Meia-noite, Floresta e Rosa",
        Perm::VipColors => "Cor principal e cor secundária",
        Perm::VipCorners => "Formato de botões e caixas",
        Perm::VipLayout => "Mensagens, densidade e tamanho da fonte",
        Perm::VipFrame => "Formato e moldura da foto de perfil",
        Perm::VipFont => "Trocar a letra do app de PC",
        Perm::VipSounds => "Trocar o timbre ou usar um som seu, no app de PC",
        Perm::RequireTwoFactor => "Quem tem o cargo só entra com a verificação em duas etapas",
        _ => return None,
    })
}

fn when(ms: i64, h24: bool) -> String {
    if ms <= 0 { return "—".into() }
    let d = day_name(ms as f64);
    let d = if d == "Hoje" || d == "Ontem" { d.to_lowercase() } else { date(ms as f64) };
    format!("{d} {}", hm(ms as f64, h24))
}

fn bytes(n: i64) -> String {
    let n = n as f64;
    if n >= 1e9 { format!("{:.1} GB", n / 1e9) } else if n >= 1e6 { format!("{:.1} MB", n / 1e6) } else { format!("{:.0} KB", (n / 1e3).max(1.0)) }
}

fn ago(ms: i64) -> String {
    let plural = |n: i64, one: &str, many: &str| format!("há {n} {}", if n == 1 { one } else { many });
    match ms / 60_000 {
        m if m < 1 => "agora há pouco".into(),
        m if m < 60 => plural(m, "minuto", "minutos"),
        m if m < 1440 => plural(m / 60, "hora", "horas"),
        m => plural(m / 1440, "dia", "dias"),
    }
}

fn call_time(s: i64) -> String {
    match (s / 3600, s % 3600 / 60) {
        (0, 0) => "menos de 1 min".into(),
        (0, m) => format!("{m} min"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn thousands(n: i64) -> String {
    let d = n.unsigned_abs().to_string();
    let mut out = String::new();
    for (i, ch) in d.chars().enumerate() {
        if i > 0 && (d.len() - i) % 3 == 0 { out.push('.') }
        out.push(ch);
    }
    out
}


/// Membros: contas do servidor e o botão de convidar. Tocar numa pessoa abre a conta dela.
#[component]
fn MembersTab(c: Ctx) -> impl IntoView {
    let nav = expect_context::<Nav>();
    let users = RwSignal::new(Vec::<AdminUser>::new());
    let open = RwSignal::new(String::new());
    let q = RwSignal::new(String::new());
    let see = c.perm_now("admin_tab_members");
    let reload = move || if see { spawn_local(async move {
        match c.api().admin_users().await { Ok(v) => { let _ = users.try_set(v); } Err(e) => c.fail(e) }
    }) };
    reload();
    on_tick(c, reload);
    // chegou da Visão geral pelo aviso de convites
    let invite = RwSignal::new(nav.invite.get_untracked());
    nav.invite.set(false);
    let put = move |u: AdminUser| users.update(|v| if let Some(x) = v.iter_mut().find(|x| x.user.id == u.user.id) { *x = u });
    let list = move || {
        let q = q.get().trim().to_lowercase();
        let q = q.trim_start_matches('@');
        let mut v: Vec<AdminUser> = users.get().into_iter().filter(|u| q.is_empty() || u.user.display_name.to_lowercase().contains(q) || u.user.username.to_lowercase().contains(q) || u.email.as_deref().unwrap_or("").to_lowercase().contains(q)).collect();
        v.sort_by_key(|u| (u.disabled, u.user.role != Role::Owner, u.user.display_name.to_lowercase()));
        v
    };
    view! {
        <div class="wc">
            <div class="row mbh">
                {see.then(|| view! { <label class="fld f1"><I n="search" class="sm" /><input placeholder="Buscar por nome, @ ou e-mail" on:input=move |e| q.set(event_target_value(&e)) /></label> })}
                <Show when=move || c.perm("admin_tab_invites")><button type="button" class="sbt y wbtn" on:click=move |_| invite.set(true)><I n="plus" class="xs" />"Convidar pessoas"</button></Show>
            </div>
            {see.then(|| view! {
                <div class="tb mb">
                    <div class="hd"><span>"Pessoa"</span><span>"Cargos"</span><span>"Situação"</span><span>"Último acesso"</span></div>
                    <For each=list key=|u| (u.user.id, u.disabled, u.roles.clone(), u.last_seen, u.user.display_name.clone()) children=move |u| {
                        let (id, off, seen) = (u.user.id, u.disabled, u.last_seen);
                        let name = u.user.username.clone();
                        let mine = u.roles.clone();
                        let roles = Memo::new(move |_| sorted_roles(c).into_iter().filter(|r| mine.contains(&r.id)).map(|r| (r.name, if r.color.is_empty() { "var(--mute)".to_string() } else { r.color })).collect::<Vec<_>>());
                        let on = move || c.online.get().contains(&id);
                        let st = move || { let (k, t) = if off { ("var(--red)", "Desativada") } else if on() { ("var(--green)", "Online") } else { ("var(--mute)", "Offline") }; view! { <span class="stt" style=format!("--sc:{k}")>{t}</span> } };
                        let last = move || if on() {
                            let p = c.members.with(|m| m.iter().find(|m| m.user.id == id).map(|m| m.platform.clone())).unwrap_or_default();
                            format!("agora · {}", match p.as_str() { "mobile" => "site no celular", "pc" => "site no PC", "web" => "site", _ => "app" })
                        } else { seen.map(|t| ago(now() as i64 - t)).unwrap_or_else(|| "nunca entrou".into()) };
                        view! {
                            <button type="button" class="rw1" class:dim=off on:click=move |_| open.set(name.clone())>
                                <span class="cl phw"><Av c=c id=id name=u.user.display_name.clone() size=40 status=true /><span class="who"><b><CName c=c id=id name=u.user.display_name.clone() /></b><small>{format!("@{}", u.user.username)}</small></span></span>
                                <span class="pils pcx">{move || {
                                    // quem tem muitos cargos não estica a linha: mostra os primeiros e quantos faltam
                                    let all = roles.get();
                                    let more = all.len().saturating_sub(5);
                                    view! {
                                        {all.into_iter().take(5).map(|(n, k)| view! { <span class="pil" style=format!("--c:{k}")>{n}</span> }).collect_view()}
                                        {(more > 0).then(|| view! { <span class="pil">{format!("+{more}")}</span> })}
                                    }
                                }}</span>
                                <span class="pcx">{st}</span>
                                <span class="pcx">{last}</span>
                                <span class="phx rgt">{st}<small>{move || roles.get().into_iter().map(|r| r.0).collect::<Vec<_>>().join(", ")}</small></span>
                                <span class="ib"><I n="dots" class="sm" /></span>
                            </button>
                        }
                    } />
                </div>
            })}
        </div>
        <Show when=move || invite.get()><InvitesWin c=c close=Callback::new(move |_| invite.set(false)) /></Show>
        {move || {
            let o = open.get();
            users.get_untracked().into_iter().find(|u| !o.is_empty() && u.user.username == o).map(|u| view! {
                <UserWin c=c u=u put=Callback::new(put) reload=Callback::new(move |_| reload()) open=open />
            })
        }}
    }
}

/// Janela da conta: Perfil, Cargos, Ações, Atividade e, para quem pode, Coroa e Liberações.
#[component]
fn UserWin(c: Ctx, u: AdminUser, put: Callback<AdminUser>, reload: Callback<()>, open: RwSignal<String>) -> impl IntoView {
    let tab = RwSignal::new(0u8);
    let cur = RwSignal::new(u.clone());
    // Dono supremo (a primeira conta) e a coroa dele
    let crown = RwSignal::new(None::<CrownDto>);
    spawn_local(async move { if let Ok(k) = c.api().crown().await { crown.set(Some(k)) } });
    let act = RwSignal::new(None::<UserActivity>);
    let uname = u.user.username.clone();
    {
        let n = uname.clone();
        spawn_local(async move { if let Ok(a) = c.api().user_activity(&n).await { act.set(Some(a)) } });
    }
    let me = c.user.get_untracked();
    let me_owner = me.as_ref().is_some_and(|m| m.role == Role::Owner);
    let is_self = me.as_ref().is_some_and(|m| m.id == u.user.id);
    let target_owner = u.user.role == Role::Owner;
    // mesma regra do servidor: o Dono supremo mexe em todos, ninguém mexe nele, e os demais só em quem está abaixo
    let supreme = c.crown.get_untracked().map(|k| k.user_id).unwrap_or(0);
    let me_id = me.as_ref().map(|m| m.id).unwrap_or(0);
    let manageable = if u.user.id == supreme { me_id == supreme } else {
        me_id == supreme || rank(c, &my_roles_of(c, me_id), me.as_ref().map(|m| m.role).unwrap_or(Role::Member)) < rank(c, &u.roles, u.user.role)
    };
    let can_edit = c.perm("edit_users") && (is_self || manageable);
    let can_disable = c.perm("disable_users") && !is_self && manageable;
    let can_delete = c.perm("delete_users") && !is_self && manageable;
    // mesma regra do servidor: ninguém mexe nos próprios cargos, só o Dono supremo; e ninguém mexe nos dele
    let can_roles = c.perm("manage_roles") && if is_self { me_id == supreme } else { manageable && (u.user.id != supreme || me_id == supreme) };
    let can_reset = me_owner && !is_self && !target_owner;
    let can_crown = move || is_self && crown.get().is_some_and(|k| k.user_id == me_id);
    let can_dms = (me_owner || c.perm("manage_dms")) && (is_self || manageable);
    let can_remote = me_owner;
    // abas como no app de PC: Coroa só no perfil do Dono supremo (para ele); Liberações para quem cuida das DMs
    let tabs = move || {
        let mut t = vec![(0u8, "Perfil"), (1, "Cargos"), (2, "Ações"), (3, "Atividade")];
        if can_crown() { t.push((4, "Coroa")) }
        if can_dms { t.push((5, "Liberações")) }
        t
    };
    // campos do Perfil
    let f_user = RwSignal::new(u.user.username.clone());
    let f_nick = RwSignal::new(u.user.display_name.clone());
    let f_email = RwSignal::new(u.email.clone().unwrap_or_default());
    let f_bio = RwSignal::new(u.bio.clone());
    let busy = RwSignal::new(false);
    // confirmação: (título, texto, botão, ação)
    let ask = RwSignal::new(None::<(&'static str, String, &'static str, u8)>);
    // fechar a janela com nome, e-mail ou descrição alterados pergunta antes
    track_dirty(c, move || {
        let o = cur.get();
        f_user.get().trim() != o.user.username || f_nick.get().trim() != o.user.display_name.trim()
            || f_email.get().trim() != o.email.clone().unwrap_or_default() || f_bio.get().trim() != o.bio.trim()
    });
    let close = move || guard(c, move || open.set(String::new()));
    let now = now() as i64;
    let when = move |t: i64| format!("{} às {} · {}", date(t as f64), hm(t as f64, true), ago(now - t));
    let uid = u.user.id;
    let online = move || c.members.get().iter().any(|m| m.user.id == uid && m.online);
    let save = {
        let n = uname.clone();
        Callback::new(move |_: ()| {
            if busy.get_untracked() { return }
            let o = cur.get_untracked();
            let req = AdminUpdateUserReq {
                username: Some(f_user.get_untracked().trim().to_string()).filter(|x| *x != o.user.username),
                email: Some(f_email.get_untracked().trim().to_string()).filter(|x| Some(x) != o.email.as_ref()),
                display_name: Some(f_nick.get_untracked().trim().to_string()).filter(|x| *x != o.user.display_name),
                bio: Some(f_bio.get_untracked().trim().to_string()).filter(|x| *x != o.bio),
            };
            let n = n.clone();
            busy.set(true);
            spawn_local(async move {
                match c.api().admin_update_profile(&n, &req).await {
                    Ok(v) => { cur.set(v.clone()); put.run(v); c.ok("Conta salva."); load_members(c).await; }
                    Err(e) => c.fail(e),
                }
                busy.set(false);
            });
        })
    };
    let undo = Callback::new(move |_: ()| {
        let o = cur.get_untracked();
        f_user.set(o.user.username); f_nick.set(o.user.display_name); f_email.set(o.email.unwrap_or_default()); f_bio.set(o.bio);
    });
    let run = {
        let n = uname.clone();
        move |a: u8| {
            let n = n.clone();
            ask.set(None);
            spawn_local(async move {
                let r: Result<(), String> = async {
                    match a {
                        1 => { c.api().reset_password(&n).await?; c.ok("Senha temporária enviada para o e-mail da pessoa."); }
                        2 => { c.api().reset_2fa(&n).await?; c.ok("2FA resetado."); reload.run(()); }
                        3 => { let v = c.api().set_disabled(&n, !cur.get_untracked().disabled).await?; cur.set(v.clone()); put.run(v); load_members(c).await; }
                        _ => { c.api().delete_user(&n).await?; open.set(String::new()); reload.run(()); load_members(c).await; }
                    }
                    Ok(())
                }.await;
                if let Err(e) = r { c.fail(e) }
            });
        }
    };
    // como no app de PC: todos os cargos (Dono, Admin e Membro inclusive); quem não é Dono só vê os que não dão mais do que ele tem
    let roles = move || {
        let mine = c.perms.get();
        let mut r: Vec<RoleDef> = c.roles.get().into_iter().filter(|r| me_owner || r.perms.iter().all(|p| mine.contains(p))).collect();
        r.sort_by_key(|r| (r.position, r.id));
        r
    };
    let at = format!("{} (@{})", u.user.display_name, u.user.username);
    let (at1, at2, at3, at4) = (at.clone(), at.clone(), u.user.display_name.clone(), at);
    let rn = uname.clone();
    let (dm_u, dm_n) = (uname.clone(), u.user.display_name.clone());
    // foto e banner: o que a pessoa já tem e a janelinha aberta ("" = nenhuma)
    let (has_ph, has_bn, imgw) = (RwSignal::new(false), RwSignal::new(false), RwSignal::new(""));
    Effect::new(move |_| {
        let ver = c.av_ver.get();
        spawn_local(async move {
            for (what, has) in [("avatar", has_ph), ("banner", has_bn)] {
                if let Ok(v) = crate::ui::blob_url(&format!("{}/users/{uid}/{what}", c.base_url()), &c.tok(), ver).await {
                    let _ = has.try_set(v.as_string().is_some_and(|x| !x.is_empty()));
                }
            }
        });
    });
    let img_n = uname.clone();
    let created = u.created_at;
    let field = move |l: &'static str, id: &'static str, v: RwSignal<String>, max: &'static str| view! {
        <div><label class="lbx" for=id>{l}</label><div class="fld"><input id=id maxlength=max prop:disabled=!can_edit prop:value=move || v.get() on:input=move |e| v.set(event_target_value(&e)) /></div></div>
    };
    let state = move || {
        if cur.get().disabled { return ("var(--red)", "Desativada".to_string()) }
        if online() { return ("var(--green)", "Online".into()) }
        ("var(--mute)", act.get().and_then(|a| a.last_online).map(|t| format!("Visto {}", ago(now - t))).unwrap_or_else(|| "Offline".into()))
    };
    view! {
        <Dlg title=Signal::derive(move || format!("Conta de {}", cur.get().user.display_name)) sub=Signal::derive(move || if created > 0 { format!("Desde {}", date(created as f64)) } else { String::new() }) close=Callback::new(move |_| close())>
            <div class="bdy">
                <div class="me1"><Av c=c id=uid name=u.user.display_name.clone() size=52 status=true />
                    <span class="f1"><b>{move || view! { <CName c=c id=uid name=cur.get().user.display_name /> }}</b><small>{move || { let u = cur.get(); match u.email { Some(e) if !e.is_empty() => format!("@{} · {e}", u.user.username), _ => format!("@{}", u.user.username) } }}</small></span>
                    {move || { let (k, t) = state(); view! { <span class="stt" style=format!("--sc:{k}")>{t}</span> } }}</div>
                <div class="ptabs">{move || tabs().into_iter().map(|(i, t)| view! { <button type="button" class:on=move || tab.get() == i on:click=move |_| tab.set(i)>{t}</button> }).collect_view()}</div>
                <Show when=move || tab.get() == 0>
                    <div class="bx">
                        // computador: a câmera só aparece com o mouse em cima; celular: selo pequeno sempre à vista (web/style.css, .adm)
                        {can_edit.then(|| view! {
                            <button type="button" class="pcap adm" on:click=move |_| imgw.set("banner") aria-label="Banner"><crate::profile::Banner c=c id=uid /><span class="tx"><I n="photo-camera" />{move || if has_bn.get() { "Trocar banner" } else { "Adicionar banner" }}</span><em class="selo"><I n="photo-camera" class="sm" /></em></button>
                            <button type="button" class="pav adm" on:click=move |_| imgw.set("avatar") aria-label="Foto de perfil"><Av c=c id=uid name=u.user.display_name.clone() size=88 /><span class="cam"><I n="photo-camera" class="sm" /></span><em class="ov"><I n="photo-camera" /></em></button>
                        })}
                        <div class="pc2 mt1">
                            {field("Nome único (usado para entrar)", "uw-user", f_user, "32")}
                            {field("Apelido (nome mostrado)", "uw-nick", f_nick, "32")}
                            {field("E-mail", "uw-mail", f_email, "200")}
                            {field("Sobre mim (até 190 letras)", "uw-bio", f_bio, "190")}
                        </div>
                    </div>
                    {(!can_edit).then(|| view! { <p class="hb">"Você não pode editar esta conta."</p> })}
                </Show>
                <Show when=move || tab.get() == 1>
                    {(!can_roles).then(|| view! { <p class="hb">{if is_self { "Só o Dono supremo muda os próprios cargos." } else { "Você não pode mudar os cargos desta conta." }}</p> })}
                    <div class="bx t">
                        {move || roles().is_empty().then(|| view! { <p class="hb">"Nenhum cargo disponível para você."</p> })}
                        <For each=roles key=|r| r.id children={let rn = rn.clone(); move |r| {
                            let rid = r.id;
                            let has = move || cur.get().roles.contains(&rid);
                            let col = if r.color.is_empty() { "var(--mute)".to_string() } else { r.color.clone() };
                            let n = rn.clone();
                            view! {
                                <div class="tr"><span><span class="pil" style=format!("--c:{col}")>{r.name.clone()}</span></span>
                                    <button type="button" class="sw" class:on=has disabled=!can_roles aria-label=r.name.clone() on:click=move |_| {
                                        let n = n.clone();
                                        let on = !untrack(has);
                                        spawn_local(async move { match c.api().assign_role(&n, rid, on).await { Ok(v) => { cur.set(v.clone()); put.run(v); load_members(c).await } Err(e) => c.fail(e) } });
                                    }></button></div>
                            }
                        }} />
                    </div>
                </Show>
                <Show when=move || tab.get() == 2>
                    {(!can_reset && !can_disable && !can_delete).then(|| view! { <p class="hb">"Nenhuma ação disponível para você nesta conta."</p> })}
                    {can_reset.then(|| { let (a1, a2) = (at1.clone(), at2.clone()); view! {
                        <div class="bx t">
                            <div class="tr"><span>"Resetar senha"<small>"Manda uma senha temporária por e-mail e desconecta a pessoa."</small></span>
                                <button type="button" class="sbt" on:click=move |_| ask.set(Some(("Resetar senha", format!("Resetar a senha de {a1}? Uma senha temporária é enviada para o e-mail da conta, a pessoa é desconectada de todos os aparelhos e precisa criar uma senha nova ao entrar."), "Resetar senha", 1)))>"Resetar"</button></div>
                            <div class="tr"><span>"Resetar 2FA"<small>"Para quem perdeu o celular da verificação em duas etapas."</small></span>
                                <button type="button" class="sbt" on:click=move |_| ask.set(Some(("Resetar 2FA", format!("Desligar a verificação em duas etapas de {a2}? Use quando a pessoa perdeu o celular. Ela é desconectada de todos os aparelhos; se o cargo exigir, ativa de novo ao entrar."), "Resetar 2FA", 2)))>"Resetar"</button></div>
                        </div>
                    } })}
                    {(can_disable || can_delete).then(|| { let (a3, a4) = (at3.clone(), at4.clone()); view! {
                        <div class="bx t dz">
                            {can_disable.then(|| view! { <div class="tr"><span><span class="redt">{move || if cur.get().disabled { "Reativar conta" } else { "Desativar conta" }}</span><small>{move || if cur.get().disabled { "A pessoa volta a conseguir entrar." } else { "A pessoa sai na hora e só volta se você reativar." }}</small></span>
                                <button type="button" class="sbt r" on:click=move |_| if cur.get_untracked().disabled { ask.set(Some(("Reativar conta", format!("Reativar a conta de {a3}? A pessoa volta a conseguir entrar."), "Reativar", 3))) } else { ask.set(Some(("Desativar conta", format!("Desativar a conta de {a3}? A pessoa é desconectada e não consegue entrar até ser reativada."), "Desativar", 3))) }>{move || if cur.get().disabled { "Reativar" } else { "Desativar" }}</button></div> })}
                            {can_delete.then(|| view! { <div class="tr"><span><span class="redt">"Excluir conta"</span><small>"As mensagens dos canais ficam. Não dá para desfazer."</small></span>
                                <button type="button" class="sbt r" on:click=move |_| ask.set(Some(("Excluir conta", format!("Excluir a conta de {a4}? As mensagens dos canais ficam, com o autor \"removido\"; as conversas diretas e os arquivos da pessoa são apagados. Não tem como desfazer."), "Excluir", 4)))>"Excluir"</button></div> })}
                        </div>
                    } })}
                    {(can_reset || can_disable || can_delete).then(|| view! { <p class="hb">"Sempre pede confirmação antes de executar."</p> })}
                </Show>
                <Show when=move || tab.get() == 4><CrownTab c=c crown=crown /></Show>
                <Show when=move || tab.get() == 5><DmTab c=c uname=dm_u.clone() name=dm_n.clone() can_remote=can_remote act=act /></Show>
                <Show when=move || tab.get() == 3>
                    {move || act.get().map(|a| {
                        let created = cur.get_untracked().created_at;
                        // por onde a pessoa entrou por último
                        let (ic, plat) = match a.last_platform.as_str() {
                            "mobile" => (Some("mobile"), "Site no celular"),
                            "pc" => (Some("laptop"), "Site no computador"),
                            "web" => (Some("laptop"), "Site (navegador)"),
                            "app" => (Some("screen"), "App de PC"),
                            _ => (None, "Sem registro"),
                        };
                        view! {
                            <div class="pc2">
                                <div class="bx t">
                                    <div class="kv"><span>"Conta criada"</span><b>{if created > 0 { when(created) } else { "—".into() }}</b></div>
                                    <div class="kv"><span>"Última vez online"</span><b>{if a.online { "Online agora".to_string() } else { a.last_online.map(when).unwrap_or_else(|| "Nunca".into()) }}</b></div>
                                    <div class="kv"><span>"Último acesso por"</span><b>{ic.map(|n| view! { <I n=n class="xs" /> })}{plat}</b></div>
                                    <div class="kv"><span>"Aparelhos conectados agora"</span><b>{a.sessions}</b></div>
                                    <div class="kv"><span>"Verificação em duas etapas"</span><b class:green=a.two_factor>{if a.two_factor { "Ativa" } else { "Desligada" }}</b></div>
                                </div>
                                <div class="bx t">
                                    <div class="kv"><span>"Mensagens enviadas"</span><b>{thousands(a.messages)}</b></div>
                                    <div class="kv"><span>"Fotos e arquivos"</span><b>{if a.files > 0 { format!("{} ({})", thousands(a.files), bytes(a.file_bytes)) } else { "0".into() }}</b></div>
                                    <div class="kv"><span>"Tempo em chamada"</span><b>{call_time(a.call_seconds)}</b></div>
                                    {a.can_invite.then(|| view! {
                                        <div class="kv"><span>"Convidado por"</span><b>{a.invited_by.clone().unwrap_or_else(|| "Sem registro (conta antiga)".into())}</b></div>
                                        <div class="kv"><span>"Pessoas que convidou"</span><b>{a.invited.len()}</b></div>
                                        {a.invited.iter().map(|i| {
                                            // com a foto de quem entrou, como no app de PC
                                            let id = c.members.get_untracked().iter().find(|m| m.user.username.eq_ignore_ascii_case(&i.username)).map(|m| m.user.id);
                                            view! { <div class="kv sub">{id.map(|id| view! { <Av c=c id=id name=i.name.clone() size=26 /> })}<span>{i.name.clone()}</span><small>{format!("entrou em {}", date(i.at as f64))}</small></div> }
                                        }).collect_view()}
                                    })}
                                </div>
                            </div>
                            <p class="hb">"O histórico de quem fez o quê com esta conta está na aba Logs."</p>
                        }
                    })}
                </Show>
            </div>
            <SaveBar c=c on_undo=undo on_save=save />
            {move || Some(imgw.get()).filter(|w| !w.is_empty()).map(|w| view! { <ImgWin c=c user=img_n.clone() name=cur.get_untracked().user.display_name what=w has=if w == "banner" { has_bn } else { has_ph } close=Callback::new(move |_| imgw.set("")) /> })}
            {move || ask.get().map(|(t, txt, b, a)| { let run = run.clone(); view! { <Ask title=t text=txt yes=b red=b != "Reativar" on=Callback::new(move |y: bool| if y { run(a) } else { ask.set(None) }) /> } })}
        </Dlg>
    }
}

/// Posição do cargo mais alto (0 = Dono; menor = mais poder), como o servidor calcula.
fn rank(c: Ctx, ids: &[Id], base: Role) -> i32 {
    c.roles.with_untracked(|v| v.iter().filter(|r| ids.contains(&r.id)).map(|r| r.position).min())
        .unwrap_or(match base { Role::Owner => 0, Role::Admin => 1, Role::Member => 1_000_000 })
}

/// Todos os cargos de uma pessoa (o base entra com o id 1, 2 ou 3).
fn my_roles_of(c: Ctx, id: Id) -> Vec<Id> {
    c.members.with_untracked(|m| m.iter().find(|m| m.user.id == id).map(|m| m.roles.clone())).unwrap_or_default()
}

/// Janelinha da foto ou do banner de outra pessoa: trocar, remover ou fechar (a mesma do app de PC).
#[component]
fn ImgWin(c: Ctx, user: String, name: String, what: &'static str, has: RwSignal<bool>, close: Callback<()>) -> impl IntoView {
    let banner = what == "banner";
    let (t, noun) = if banner { ("Banner", "o banner") } else { ("Foto", "a foto") };
    let low = if banner { "banner" } else { "foto" };
    let u2 = user.clone();
    let pick = move |_| { let u = user.clone(); close.run(()); spawn_local(admin_img(c, u, what)) };
    let remove = move |_| {
        let u = u2.clone();
        close.run(());
        spawn_local(async move {
            match c.api().delete_user_image(&u, what).await {
                Ok(_) => { c.av_ver.update(|v| *v += 1); c.ok(if banner { "Banner removido." } else { "Foto removida." }) }
                Err(e) => c.fail(e),
            }
        });
    };
    view! {
        <div class="mshade top9" on:click=move |e| { e.stop_propagation(); close.run(()) }>
            <div class="modal confirm" on:click=|e| e.stop_propagation()>
                <h3>{format!("{t} de {name}")}</h3><p>{format!("Escolha uma imagem para {noun} desta pessoa.")}</p>
                <div class="imgw">
                    <button type="button" class="btn" on:click=pick>{move || format!("{} {low}", if has.get() { "Trocar" } else { "Adicionar" })}</button>
                    <button type="button" class="btn red" class:hid=move || !has.get() on:click=remove>{format!("Remover {low}")}</button>
                    <button type="button" class="btn ghost" on:click=move |_| close.run(())>"Fechar"</button>
                </div>
            </div>
        </div>
    }
}

/// Coroa do Dono supremo: onde aparece e qual ícone (igual ao app de PC).
#[component]
fn CrownTab(c: Ctx, crown: RwSignal<Option<CrownDto>>) -> impl IntoView {
    let save = move |icon: String, pos: String| spawn_local(async move {
        match c.api().set_crown(&icon, &pos).await { Ok(k) => { crown.set(Some(k.clone())); c.crown.set(Some(k)) } Err(e) => c.fail(e) }
    });
    let icon = move || crown.get().map(|k| k.icon).unwrap_or_default();
    let pos = move || crown.get().map(|k| k.pos).unwrap_or_default();
    const POS: [&str; 3] = ["after", "before", "photo"];
    view! {
        <Bx c=c t="Onde a coroa aparece" d="Vale na hora para todo mundo. As pessoas veem só \"Dono\"; só você vê e muda isto.">
            <Seg opts=opts(["Depois do nome", "Antes do nome", "Na foto"]) v=Signal::derive(move || POS.iter().position(|p| *p == pos()).unwrap_or(0)) on=Callback::new(move |i: usize| save(untrack(icon), POS[i.min(2)].to_string())) /></Bx>
        <Bx c=c t="Ícone">
            <div class="cicons">
                {["crown", "star", "diamond", "bolt", "heart"].into_iter().map(|k| view! { <button type="button" class:on=move || icon() == k on:click=move |_| save(k.to_string(), untrack(pos)) aria-label=k><I n=if k == "crown" { "crown-fill" } else { k } /></button> }).collect_view()}
                <button type="button" class="hide" class:on=move || icon().is_empty() on:click=move |_| save(String::new(), untrack(pos))>"Ocultar"</button>
            </div></Bx>
    }
}

/// Liberações: acesso remoto e mensagens diretas da conta (as mensagens nunca aparecem aqui).
#[component]
fn DmTab(c: Ctx, uname: String, name: String, can_remote: bool, act: RwSignal<Option<UserActivity>>) -> impl IntoView {
    let access = RwSignal::new(None::<DmAccess>);
    let rows = RwSignal::new(Vec::<DmAdminRow>::new());
    let ask = RwSignal::new(None::<(String, String)>);
    let load = {
        let u = uname.clone();
        move || {
            let u = u.clone();
            spawn_local(async move {
                match c.api().member_dm_access(&u).await { Ok(a) => access.set(Some(a)), Err(e) => c.fail(e) }
                if let Ok(r) = c.api().member_dms(&u).await { rows.set(r) }
            });
        }
    };
    load();
    let remote = RwSignal::new(act.get_untracked().is_some_and(|a| a.remote_allowed));
    Effect::new(move |_| if let Some(a) = act.get() { remote.set(a.remote_allowed) });
    let u1 = uname.clone();
    let set_remote = Callback::new(move |_| {
        let (u, on) = (u1.clone(), remote.get_untracked());
        spawn_local(async move { if let Err(e) = c.api().set_remote_access(&u, on).await { c.fail(e); remote.set(!on) } });
    });
    let dm_on = RwSignal::new(false);
    Effect::new(move |_| if let Some(a) = access.get() { dm_on.set(a.allowed) });
    let (u2, l2) = (uname.clone(), load.clone());
    let set_dm = Callback::new(move |_| {
        let (u, on, l) = (u2.clone(), dm_on.get_untracked(), l2.clone());
        spawn_local(async move { match c.api().set_member_dm_access(&u, if on { 1 } else { 2 }).await { Ok(_) => l(), Err(e) => c.fail(e) } });
    });
    let (u3, l3) = (uname.clone(), load.clone());
    let (u4, l4) = (uname.clone(), load.clone());
    view! {
        <div class="bx t">
            {can_remote.then(|| view! {
                {move || if act.get().is_some_and(|a| a.remote_locked) {
                    view! { <div class="tr"><span>"Acesso remoto"<small>"Donos sempre podem pedir."</small></span><span class="stt">"Liberado"</span></div> }.into_any()
                } else {
                    view! { <SwRow t="Acesso remoto" d="Desligado, a pessoa não vê \"Acesso remoto\", mas pode aceitar pedidos dos outros." on=remote after=set_remote /> }.into_any()
                }}
            })}
            {move || access.get().map(|a| if a.locked {
                view! { <div class="tr"><span>"Mensagens diretas"<small>{if a.allowed { "Sempre liberado para esta pessoa." } else { "Sem permissão pelo cargo." }}</small></span></div> }.into_any()
            } else { view! { <SwRow t="Mensagens diretas" on=dm_on after=set_dm /> }.into_any() })}
        </div>
        <Show when=move || access.get().is_some_and(|a| a.allowed)>
            <p class="hb">"Conversas: bloqueios e fixado. As mensagens não aparecem aqui."</p>
            <Show when=move || rows.get().is_empty()><p class="hb">"Ninguém mais pode usar mensagens diretas."</p></Show>
            <div class="tb">
            <For each=move || rows.get() key=|r| (r.user.id, r.pinned, r.blocked, r.disabled) children={let (u3, l3) = (u3.clone(), l3.clone()); move |r| {
                let status = if r.disabled { "Conta desativada" } else if r.blocked { "Bloqueado por este membro" } else if r.blocked_by_other { "Bloqueou este membro" } else if r.pinned { "Fixado no topo" } else { "Normal" };
                let other = r.user.username.clone();
                let set = { let (u, o, l) = (u3.clone(), other.clone(), l3.clone()); move |what: &'static str, on: bool| { let (u, o, l) = (u.clone(), o.clone(), l.clone()); spawn_local(async move { match c.api().member_dm_set(&u, &o, what, on).await { Ok(_) => l(), Err(e) => c.fail(e) } }) } };
                let set2 = set.clone();
                let (pinned, blocked) = (r.pinned, r.blocked);
                let oname = r.user.display_name.clone();
                view! {
                    <div class="rw1 wr" class:dim=r.disabled>
                        <Av c=c id=r.user.id name=r.user.display_name.clone() size=36 />
                        <span class="who"><b>{r.user.display_name.clone()}</b><small>{status}</small></span>
                        <span class="row">
                            {(!r.disabled).then(|| view! {
                                <button type="button" class="sbt" on:click=move |_| set("pin", !pinned)>{if pinned { "Desafixar" } else { "Fixar" }}</button>
                                <button type="button" class="sbt" on:click=move |_| set2("block", !blocked)>{if blocked { "Desbloquear" } else { "Bloquear" }}</button>
                            })}
                            <button type="button" class="sbt r" on:click={let o = other.clone(); move |_| ask.set(Some((oname.clone(), o.clone())))}>"Resetar"</button>
                        </span>
                    </div>
                }
            }} />
            </div>
        </Show>
        {move || ask.get().map(|(oname, other)| { let (u, l) = (u4.clone(), l4.clone()); let me = name.clone(); view! {
            <Ask title=format!("Zerar a DM entre {me} e {oname}?") text="Apaga de vez mensagens, fotos e anexos dos dois, inclusive da Galeria e da Lixeira. Tira o fixado. As outras conversas ficam iguais. Não dá para desfazer." yes="Apagar tudo"
                on=Callback::new(move |y: bool| { let (u, o, l) = (u.clone(), other.clone(), l.clone()); ask.set(None); if y { spawn_local(async move { match c.api().member_dm_reset(&u, &o).await { Ok(_) => { c.ok("DM zerada."); l() } Err(e) => c.fail(e) } }) } }) />
        } })}
    }
}

/// Botões com valores prontos e "Outro", que abre um campo de número.
#[component]
fn Pick(#[prop(into)] label: String, vals: &'static [i64], names: fn(i64) -> String, v: RwSignal<String>, max: i64) -> impl IntoView {
    let other = RwSignal::new(!vals.iter().any(|x| x.to_string() == v.get_untracked()));
    let mut o: Vec<String> = vals.iter().map(|x| names(*x)).collect();
    o.push("Outro".into());
    let n = vals.len();
    view! {
        <div><span class="lbx">{label}</span>
            <Seg opts=o v=Signal::derive(move || if other.get() { n } else { let x = v.get(); vals.iter().position(|k| k.to_string() == x).unwrap_or(n) })
                on=Callback::new(move |i: usize| if i < n { other.set(false); v.set(vals[i].to_string()) } else { other.set(true) }) />
            <Show when=move || other.get()><div class="mt1"><Stepper label="" v=v min=1 max=max /></div></Show></div>
    }
}

/// Convidar pessoas: universal, só um e-mail ou temporário; e os convites ativos e expirados.
#[component]
fn InvitesWin(c: Ctx, close: Callback<()>) -> impl IntoView {
    let closed = RwSignal::new(0usize);
    let lists = RwSignal::new((Vec::<AdminInvite>::new(), Vec::<AdminInvite>::new()));
    let uses = RwSignal::new("5".to_string());
    let udays = RwSignal::new("7".to_string());
    let email = RwSignal::new(String::new());
    let days = RwSignal::new("7".to_string());
    // 0 universal (vários usos), 1 único por e-mail, 2 temporário (a conta some depois de algumas horas)
    let mode = RwSignal::new(0usize);
    let tuses = RwSignal::new("1".to_string());
    let tdays = RwSignal::new("1".to_string());
    let hours = RwSignal::new("3".to_string());
    let last = RwSignal::new(String::new());
    // como terminou o envio por e-mail: (deu certo?, texto)
    let mailed = RwSignal::new((true, String::new()));
    let busy = RwSignal::new(false);
    let ask = RwSignal::new(String::new());
    let reload = move || spawn_local(async move {
        match (c.api().invites(false).await, c.api().invites(true).await) {
            (Ok(a), Ok(b)) => { let _ = lists.try_set((a, b)); }
            (Err(e), _) | (_, Err(e)) => c.fail(e),
        }
    });
    reload();
    on_tick(c, reload);
    let link = move |code: &str| format!("{}/app/convite/{code}", c.base_url());
    let create = move |_| {
        if busy.get_untracked() { return }
        let mut req = match mode.get_untracked() {
            1 => {
                let e = email.get_untracked().trim().to_string();
                if !e.contains('@') { return c.fail("Escreva o e-mail de quem vai receber.") }
                CreateInviteReq { uses: Some(1), email: Some(e), days: days.get_untracked().parse().ok(), send: false, account_hours: None }
            }
            2 => {
                let h: i32 = hours.get_untracked().parse().unwrap_or(0);
                if !(1..=24).contains(&h) { return c.fail("A conta temporária dura de 1 a 24 horas.") }
                CreateInviteReq { uses: tuses.get_untracked().parse().ok(), email: None, days: tdays.get_untracked().parse().ok(), send: false, account_hours: Some(h) }
            }
            _ => CreateInviteReq { uses: uses.get_untracked().parse().ok(), email: None, days: udays.get_untracked().parse().ok(), send: false, account_hours: None },
        };
        busy.set(true);
        mailed.set((true, String::new()));
        last.set(String::new());
        spawn_local(async move {
            let to = req.email.clone();
            if to.is_some() {
                match crate::api::auth_config(&c.base_url()).await {
                    Ok(cfg) => req.send = cfg.smtp,
                    Err(e) => { busy.set(false); return c.fail(e) }
                }
            }
            match c.api().create_invite(&req).await {
                Ok(r) => {
                    mailed.set(match to {
                        None => (true, String::new()),
                        Some(to) if r.emailed => (true, format!("Convite enviado para {to}.")),
                        Some(_) if req.send => (false, "Não consegui enviar o e-mail. Copie o link abaixo e mande você mesmo.".into()),
                        Some(_) => (false, "Este servidor não envia e-mail. Copie o link abaixo e mande você mesmo.".into()),
                    });
                    last.set(r.code); email.set(String::new()); closed.set(0); reload()
                }
                Err(e) => c.fail(e),
            }
            busy.set(false);
        });
    };
    let plural = |n: &str, one: &str, many: &str| if n == "1" { format!("1 {one}") } else { format!("{n} {many}") };
    let host = c.base_url().split("://").last().unwrap_or_default().to_string();
    view! {
        <Dlg title="Convidar pessoas" sub="Gere um link e mande para quem você quer." close=close>
            <div class="bdy">
                <Seg opts=opts(["Universal", "Só um e-mail", "Temporário"]) v=mode on=Callback::new(move |i| { mode.set(i); last.set(String::new()); mailed.set((true, String::new())) }) />
                {move || match mode.get() {
                    1 => view! {
                        <div class="pc2">
                            <div><label class="lbx" for="iv-mail">"E-mail de quem vai receber"</label><div class="fld"><I n="mail" class="sm" /><input id="iv-mail" type="email" placeholder="pessoa@exemplo.com" prop:value=move || email.get() on:input=move |e| email.set(event_target_value(&e)) /></div></div>
                            <Pick label="Vale por" vals=&[1, 7, 30] names=|d| if d == 1 { "1 dia".into() } else { format!("{d} dias") } v=days max=365 />
                        </div>
                        <p class="hb">"O convite vai por e-mail e só essa pessoa consegue usar."</p>
                    }.into_any(),
                    2 => view! {
                        <div class="pc2">
                            <Pick label="Quanto tempo a conta dura" vals=&[1, 3, 12, 24] names=|h| format!("{h} h") v=hours max=24 />
                            <Pick label="Quantas pessoas podem usar" vals=&[1, 5, 10] names=|n| n.to_string() v=tuses max=100 />
                        </div>
                        <Pick label="O convite vale por" vals=&[1, 7, 30] names=|d| if d == 1 { "1 dia".into() } else { format!("{d} dias") } v=tdays max=365 />
                        <p class="hb">{move || format!("A conta criada por este link é apagada sozinha {} depois.", plural(&hours.get(), "hora", "horas"))}</p>
                    }.into_any(),
                    _ => view! {
                        <div class="pc2">
                            <Pick label="Vale por" vals=&[1, 7, 30] names=|d| if d == 1 { "1 dia".into() } else { format!("{d} dias") } v=udays max=365 />
                            <Pick label="Quantas pessoas podem usar" vals=&[1, 5, 10] names=|n| n.to_string() v=uses max=100 />
                        </div>
                        <p class="hb">{move || format!("Qualquer pessoa com o link entra, até {}, {}.", plural(&uses.get(), "vez", "vezes"), if udays.get() == "1" { "no próximo dia".to_string() } else { format!("nos próximos {} dias", udays.get()) })}</p>
                    }.into_any(),
                }}
                <Show when=move || !mailed.get().1.is_empty()><p class:msg-ok=move || mailed.get().0 class:msg-err=move || !mailed.get().0>{move || mailed.get().1}</p></Show>
                <div class="ilnk">
                    {let host = host.clone(); move || { let l = last.get(); if l.is_empty() { view! { <p>"O link aparece aqui, pronto para copiar."</p> }.into_any() } else { view! { <p>{format!("{host}/app/convite/")}<b>{l}</b></p> }.into_any() } }}
                    <div class="row">
                        <Show when=move || !last.get().is_empty()><button type="button" class="sbt f1" on:click=move |_| { copy_text(&link(&last.get_untracked())); c.info("Link copiado.") }><I n="copy" class="xs" />"Copiar link"</button></Show>
                        <button type="button" class="sbt y f1" disabled=move || busy.get() on:click=create>{move || if mode.get() == 1 { view! { <I n="send" class="xs" /> } } else { view! { <I n="plus" class="xs" /> } }}{move || match (busy.get(), mode.get()) { (true, 1) => "Enviando…", (true, _) => "Gerando…", (_, 1) => "Enviar convite", _ => "Gerar link" }}</button>
                    </div>
                </div>
                <Seg opts=Signal::derive(move || lists.with(|l| vec![format!("Ativos ({})", l.0.len()), format!("Expirados ({})", l.1.len())])) v=closed on=Callback::new(move |i| closed.set(i)) />
                {move || { let off = closed.get() == 1; let l = lists.get(); let l = if off { l.1 } else { l.0 }; if l.is_empty() { view! { <p class="hb">{if off { "Nenhum convite expirado." } else { "Nenhum convite ativo." }}</p> }.into_any() } else { view! {
                    <div class="tb">{l.into_iter().map(|i| {
                        let (c1, c2) = (i.code.clone(), i.code.clone());
                        let max = i.max_uses.max(i.uses_left);
                        let kind = match (&i.email, i.account_hours) { (_, Some(h)) => format!("Temporário, conta de {h} h"), (Some(e), None) => e.clone(), _ => "Universal".into() };
                        let used = format!("{} de {max} {}", max - i.uses_left, if max == 1 { "uso" } else { "usos" });
                        let left = i.expires_at.map(|t| t - now() as i64);
                        let end = if off { match &i.revoked_by { Some(r) => format!("encerrado por {r}"), None if i.uses_left == 0 => "todos os usos feitos".into(), None => "venceu".into() } }
                            else { match left { None => "nunca vence".into(), Some(t) if t <= 86_400_000 => format!("vence {}", when(i.expires_at.unwrap_or(0), !c.look.get_untracked().hour12)), Some(t) => format!("vence em {} dias", (t + 43_200_000) / 86_400_000) } };
                        let soon = !off && left.is_some_and(|t| t <= 86_400_000);
                        let by = format!("Criado por {} em {}", i.created_by_name, date(i.created_at as f64));
                        let who: Vec<String> = i.used_by.iter().map(|u| u.name.clone()).collect();
                        view! {
                            <div class="rw1"><span class="who"><b>{i.code.clone()}</b><small>{format!("{kind} · {used} · ")}<span class:warn=soon>{end}</span></small><small>{by}{(!who.is_empty()).then(|| format!(" · usado por {}", who.join(", ")))}</small></span>
                                {(!off).then(|| view! {
                                    <button type="button" class="ib" title="Copiar link" aria-label="Copiar link" on:click=move |_| { copy_text(&link(&c1)); c.info("Link copiado.") }><I n="copy" class="sm" /></button>
                                    <button type="button" class="ib redt" title="Encerrar convite" aria-label="Encerrar convite" on:click=move |_| ask.set(c2.clone())><I n="ban" class="sm" /></button>
                                })}</div>
                        }
                    }).collect_view()}</div>
                }.into_any() } }}
            </div>
            {move || Some(ask.get()).filter(|k| !k.is_empty()).map(|k| { let t = format!("Encerrar o convite {k}? O link para de funcionar na hora. Quem já entrou continua."); view! {
                <Ask title="Encerrar convite" text=t yes="Encerrar" on=Callback::new(move |y: bool| { let k = k.clone(); ask.set(String::new()); if y { spawn_local(async move { match c.api().revoke_invite(&k).await { Ok(_) => reload(), Err(e) => c.fail(e) } }) } }) />
            } })}
        </Dlg>
    }
}

/// Logs: tudo, só administração ou só atividade, com filtro por pessoa e ação; carrega de 50 em 50.
#[component]
fn LogsTab(c: Ctx) -> impl IntoView {
    const CATS: [&str; 3] = ["", "admin", "activity"];
    let cat = RwSignal::new(0usize);
    let (who, what) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let list = RwSignal::new(None::<Vec<AuditEntry>>);
    let more = RwSignal::new(false);
    let load = move |reset: bool| spawn_local(async move {
        let before = if reset { None } else { list.with_untracked(|l| l.as_ref().and_then(|l| l.last().map(|e| e.id))) };
        let (a, p) = (crate::logtext::log_action_query(&what.get_untracked()), crate::logtext::search_key(&who.get_untracked()));
        match c.api().logs(CATS[cat.get_untracked()], &a, &p, before).await {
            Ok(v) => { let _ = more.try_set(v.len() >= 50); let _ = list.try_update(|l| if reset { *l = Some(v) } else { l.get_or_insert_default().extend(v) }); }
            Err(e) => c.fail(e),
        }
    });
    load(true);
    let field = move |ic: &'static str, ph: &'static str, v: RwSignal<String>| view! { <label class="fld f1"><I n=ic class="sm" /><input placeholder=ph prop:value=move || v.get() on:input=move |e| v.set(event_target_value(&e)) on:keydown=move |e| if e.key() == "Enter" { load(true) } /></label> };
    view! {
        <div class="wc">
            <Seg opts=opts(["Todos", "Administrativos", "Atividade"]) v=cat on=Callback::new(move |i| { cat.set(i); load(true) }) />
            <div class="row">{field("users", "Pessoa", who)}{field("search", "Ação", what)}<button type="button" class="sbt" on:click=move |_| load(true)><I n="sliders" class="xs" />"Filtrar"</button></div>
            {move || list.with(|l| l.as_ref().is_some_and(|l| l.is_empty())).then(|| view! { <p class="hb">"Nada encontrado."</p> })}
            <div class="tb lg1" class:vz=move || list.with(|l| l.as_ref().is_none_or(|l| l.is_empty()))>
                <div class="hd"><span>"Quando"</span><span>"Quem"</span><span>"O que fez"</span><span>"Detalhe"</span></div>
                <For each=move || list.get().unwrap_or_default() key=|e| e.id children=move |e| {
                    let (t, d) = crate::logtext::describe_log(&e.action, &e.target, &e.detail);
                    let t = lower_first(&t);
                    let w = when(e.ts, !c.look.get_untracked().hour12);
                    let sub = if d.is_empty() { w.clone() } else { format!("{w} · {d}") };
                    view! {
                        <div class="rw1"><span class="pcx">{w}</span><span class="cl"><Who c=c name=e.actor_name.clone() size=32 /><b class="pcx hdc">{shown(c, &e.actor_name)}</b></span><span class="pcx txc">{t.clone()}</span><span class="pcx dtl">{d}</span>
                            <span class="who phx"><span class="txc"><b>{shown(c, &e.actor_name)}</b>" "{t}</span><small>{sub}</small></span></div>
                    }
                } />
            </div>
            <Show when=move || more.get()><button type="button" class="sbt" on:click=move |_| load(false)>"Carregar mais"</button></Show>
        </div>
    }
}

/// Em que aba do editor de cargo a permissão aparece (igual ao app de PC): 1 gerais, 2 administrativas, 3 VIP.
fn perm_group(p: Perm) -> u8 {
    match p {
        Perm::DirectMessages | Perm::CreateInvites | Perm::RequireTwoFactor | Perm::RemoteAccess => 1,
        Perm::AnimatedBanner | Perm::CustomBackground | Perm::IgnoreLimits => 3,
        Perm::VipThemes | Perm::VipColors | Perm::VipCorners | Perm::VipFont | Perm::VipFrame | Perm::VipSounds | Perm::VipLayout => 3,
        _ => 2,
    }
}

/// Troca a foto ou o banner de outra conta (painel de administração).
async fn admin_img(c: Ctx, username: String, what: &'static str) {
    let shape = if what == "banner" { crate::crop::Shape::Banner } else { crate::crop::Shape::Avatar };
    crate::crop::pick_crop(c, format!("{}/admin/users/{username}/{what}", c.base_url()), shape, Callback::new(move |_| c.av_ver.update(|v| *v += 1))).await;
}

fn snap_now(name: RwSignal<String>, color: RwSignal<String>, sep: RwSignal<bool>, men: RwSignal<bool>, perms: RwSignal<Vec<String>>) -> (String, String, bool, bool, Vec<String>) {
    let mut p = perms.get_untracked();
    p.sort();
    (name.get_untracked(), color.get_untracked(), sep.get_untracked(), men.get_untracked(), p)
}
