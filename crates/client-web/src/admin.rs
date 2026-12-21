//! Administração > Servidor: abas Geral (nome e foto) e Canais.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;


use crate::state::*;
use crate::ui::*;
use crate::improve::ImproveTab;

/// As 10 abas do app de PC, na mesma ordem; cada uma depende da permissão da aba.
const TABS: [(&str, &str, &str); 7] = [
    ("Visão geral", "admin_tab_overview", "eye"),
    ("Membros", "admin_tab_members", "users"),
    ("Convites", "admin_tab_invites", "plus"),
    ("Cargos", "admin_tab_roles", "crown"),
    ("Logs", "admin_tab_logs", "file-text"),
    ("Servidor", "admin_tab_channels", "folder-cog"),
    ("Melhorias", "admin_tab_improve", "bulb"),
];

#[derive(Clone, Copy)]
struct Retab(RwSignal<u32>);

#[component]
pub fn AdminServer(c: Ctx) -> impl IntoView {
    let allowed = move |i: usize| c.perm("admin_panel") && c.perm(TABS[i].1);
    // ordem e abas escondidas escolhidas pela pessoa (guardadas neste aparelho, como no app de PC)
    let ids = |k: &str| sget(k).unwrap_or_default().split(',').filter_map(|x| x.trim().parse::<usize>().ok()).collect::<Vec<_>>();
    let order = RwSignal::new(ids("admin_tab_order"));
    let hidden = RwSignal::new(ids("admin_tab_hidden"));
    // abas liberadas, na ordem da pessoa, com "aparece?" (se todas estiverem escondidas, mostra todas)
    let prefs = Memo::new(move |_| {
        let mut v: Vec<usize> = Vec::new();
        for i in order.get().into_iter().chain(0..TABS.len()) {
            if i < TABS.len() && !v.contains(&i) && allowed(i) { v.push(i) }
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
    let outside = window_event_listener(leptos::ev::pointerdown, move |e| {
        use wasm_bindgen::JsCast;
        if !tune.get_untracked() { return }
        let inside = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).is_some_and(|el| el.closest(".tpop, .atune").ok().flatten().is_some());
        if !inside { tune.set(false) }
    });
    on_cleanup(move || outside.remove());
    let mv = move |k: usize, d: i32| {
        let mut l = prefs.get_untracked();
        let j = k as i32 + d;
        if j < 0 || j as usize >= l.len() { return }
        let t = l.remove(k);
        l.insert(j as usize, t);
        commit(l);
    };
    // arrastar a linha para mudar a ordem, como no app de PC (as setas continuam valendo)
    let drag = RwSignal::new(None::<usize>);
    let over = RwSignal::new(0usize);
    let press = RwSignal::new(None::<(usize, f64, f64)>); // linha, y inicial, altura da linha
    let drop_at = move || {
        if let Some(d) = drag.get_untracked() { let o = over.get_untracked(); if o != d { mv(d, o as i32 - d as i32) } }
        drag.set(None);
        press.set(None);
    };
    let flip = move |k: usize| {
        let mut l = prefs.get_untracked();
        let others = l.iter().enumerate().filter(|(n, x)| *n != k && x.1).count();
        let Some(x) = l.get_mut(k) else { return };
        if x.1 && others == 0 { return } // sempre sobra pelo menos uma aba
        x.1 = !x.1;
        commit(l);
    };
    // só refaz a aba quando ela muda ou o acesso muda de verdade: recarregar permissões não fecha janelas abertas
    let cur = Memo::new(move |_| { let t = tab.get(); (t, allowed(t)) });
    // clicar na aba já aberta volta para o começo dela (ex.: do cargo em edição para a lista de cargos)
    let retab = RwSignal::new(0u32);
    provide_context(Retab(retab));
    view! {
        <div class="screen admin">
            <Top c=c title="Administração".to_string() back=Screen::Home />
            <div class="atabw">
                <nav class="atabs">
                    <For each=shown key=|i| *i children=move |i| view! {
                        <button class:on=move || tab.get() == i on:click=move |_| guard(c, move || { tab.set(i); retab.update(|n| *n += 1) })><I n=TABS[i].2 class="sm" />{TABS[i].0}</button>
                    } />
                </nav>
                <button class="ib atune" class:on=move || tune.get() on:click=move |_| tune.update(|t| *t = !*t) aria-label="Organizar abas" title="Organizar abas"><I n="sliders" class="sm" /></button>
                <Show when=move || tune.get()>
                    <div class="tpop">
                        <b>"Organizar abas"</b>
                        <small>"Escolha a ordem das abas e quais aparecem."</small>
                        {move || { let p = prefs.get(); let n = p.len(); p.into_iter().enumerate().map(|(k, (i, on))| view! {
                            <div class="trow" class:drag=move || drag.get() == Some(k)
                                class:ovu=move || drag.get().is_some_and(|d| over.get() == k && k < d)
                                class:ovd=move || drag.get().is_some_and(|d| over.get() == k && k > d)
                                on:pointerdown=move |e| {
                                    use wasm_bindgen::JsCast;
                                    let on_btn = e.target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()).is_some_and(|el| el.closest("button").ok().flatten().is_some());
                                    if on_btn || e.button() != 0 { return }
                                    if let Some(el) = e.current_target().and_then(|t| t.dyn_into::<web_sys::Element>().ok()) {
                                        let _ = el.set_pointer_capture(e.pointer_id());
                                        press.set(Some((k, e.client_y() as f64, el.get_bounding_client_rect().height() + 2.0)));
                                    }
                                }
                                on:pointermove=move |e| {
                                    let Some((i, y0, h)) = press.get_untracked() else { return };
                                    let dy = e.client_y() as f64 - y0;
                                    if drag.get_untracked().is_none() && dy.abs() <= 5.0 { return }
                                    let o = (i as f64 + (dy / h).round()).clamp(0.0, (n - 1) as f64) as usize;
                                    if drag.get_untracked() != Some(i) { drag.set(Some(i)) }
                                    if over.get_untracked() != o { over.set(o) }
                                }
                                on:pointerup=move |_| drop_at()
                                on:pointercancel=move |_| { drag.set(None); press.set(None) }>
                                <button class="toggle" class:on=on on:click=move |_| flip(k) aria-label=TABS[i].0></button>
                                <span class:mute=!on>{TABS[i].0}</span>
                                <button class="ib tmv" prop:disabled=k == 0 on:click=move |_| mv(k, -1) aria-label="Subir"><I n="angle-small-up" class="sm" /></button>
                                <button class="ib tmv" prop:disabled=k + 1 == n on:click=move |_| mv(k, 1) aria-label="Descer"><I n="angle-small-down" class="sm" /></button>
                            </div>
                        }).collect_view() }}
                    </div>
                </Show>
            </div>
            <div class="scroll">
                {move || { let (t, ok) = cur.get(); if !ok { view! { <p class="mute center">"Você não tem acesso a esta aba."</p> }.into_any() } else { match t {
                    0 => view! { <Overview c=c /> }.into_any(),
                    1 => view! { <MembersTab c=c /> }.into_any(),
                    2 => view! { <InvitesTab c=c /> }.into_any(),
                    3 => view! { <RolesTab c=c /> }.into_any(),
                    4 => view! { <LogsTab c=c /> }.into_any(),
                    5 => view! { <ServerTab c=c /> }.into_any(),
                    // Galeria, Lixeira e Saúde do Sistema ficam só no app de PC
                    _ => view! { <ImproveTab c=c /> }.into_any(),
                } } }}
            </div>
        </div>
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

/// Visão geral: números do servidor.
#[component]
fn Overview(c: Ctx) -> impl IntoView {
    let o = RwSignal::new(None::<novinho_proto::Overview>);
    let load = move || spawn_local(async move {
        match c.api().overview().await {
            Ok(v) => o.set(Some(v)),
            Err(e) => c.fail(e),
        }
    });
    load();
    on_tick(c, load);
    let stat = move |icon: &'static str, label: &'static str, f: fn(&novinho_proto::Overview) -> i64| view! {
        <div class="stat"><I n=icon class="sm" /><b>{move || o.get().map(|v| f(&v).to_string()).unwrap_or_else(|| "…".into())}</b><small>{label}</small></div>
    };
    view! {
        <div class="stats">
            {stat("users", "Pessoas", |v| v.users)}
            {stat("signal", "Online agora", |v| v.online)}
            {stat("hash", "Canais", |v| v.channels)}
            {stat("message", "Mensagens", |v| v.messages)}
            {stat("plus", "Convites ativos", |v| v.invites)}
        </div>
    }
}

/// Servidor: sub-abas Geral (nome e foto) e Canais.
#[component]
fn ServerTab(c: Ctx) -> impl IntoView {
    let sub = RwSignal::new(0u8);
    view! {
        <div class="seg"><button class:on=move || sub.get() == 0 on:click=move |_| guard(c, move || sub.set(0))>"Geral"</button><button class:on=move || sub.get() == 1 on:click=move |_| guard(c, move || sub.set(1))>"Canais"</button></div>
        {move || if sub.get() == 0 { view! { <General c=c /> }.into_any() } else { view! { <ChannelsTab c=c /> }.into_any() }}
    }
}

#[component]
fn General(c: Ctx) -> impl IntoView {
    let name = RwSignal::new(c.guild.get_untracked().map(|g| g.name).unwrap_or_default());
    track_dirty(c, move || c.guild.get().is_some_and(|g| name.get().trim() != g.name));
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
    let save = move |_| {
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
    };
    view! {
        <div class="card srvcard">
            <GuildIcon c=c size=72 />
            <Show when=move || c.perm("edit_server")>
                <div class="srvpic"><button class="btn alt sm auto" on:click=change><I n="camera" class="sm" />"Trocar foto"</button><small class="mute">"PNG, JPG, GIF ou SVG, até 2 MB (GIF até 4 MB)"</small></div>
            </Show>
        </div>
        <div class="card">
            <div class="label">"Capa do servidor"</div>
            <GuildBanner c=c />
            <Show when=move || c.perm("edit_server")>
                <div class="srvpic">
                    <button class="btn alt sm auto" on:click=change_banner><I n="image" class="sm" />"Trocar capa"</button>
                    <Show when=move || c.guild.get().is_some_and(|g| g.banner_at != 0)>
                        <button class="btn alt sm auto" on:click=remove_banner><I n="trash" class="sm" />"Remover"</button>
                    </Show>
                    <small class="mute">"Aparece no topo da lista de canais. Tamanho ideal 960 × 320"</small>
                </div>
            </Show>
        </div>
        <Show when=move || c.perm("edit_server")>
            <label class="field"><span>"Nome do servidor"</span><input prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></label>
            <button class="btn" on:click=save>"Salvar nome"</button>
        </Show>
    }
}

#[component]
fn ChannelsTab(c: Ctx) -> impl IntoView {
    let new_name = RwSignal::new(String::new());
    let new_kind = RwSignal::new(0u8);
    let confirm = RwSignal::new(0 as Id);
    let dragging = RwSignal::new(0 as Id);
    // põe o canal `id` na categoria `cat`, na posição `pos` (pode ser outra categoria)
    let move_to = move |id: Id, cat: Option<Id>, pos: i32| {
        spawn_local(async move { if let Err(e) = c.api().move_channel(id, cat, pos).await { c.fail(e) } });
    };
    // move o canal `id` para o lugar do canal `target`, na categoria do `target`
    let reorder = move |id: Id, target: Id| {
        if id == target {
            return;
        }
        let all = c.channels.get_untracked();
        let Some(t) = all.iter().find(|x| x.id == target).cloned() else { return };
        // o servidor tira o canal da lista e o insere nesta posição: descer = depois do alvo, subir ou vir de outra categoria = antes
        let mut sibs: Vec<&Channel> = all.iter().filter(|x| x.category_id == t.category_id && !x.name.starts_with("dm-")).collect();
        sibs.sort_by_key(|x| (x.position, x.id));
        let Some(pos) = sibs.iter().position(|x| x.id == target) else { return };
        move_to(id, t.category_id, pos as i32);
    };
    let section = move |cat: Option<Id>, title: String| {
        let list = move || { let mut v = c.channels.get().into_iter().filter(|x| x.category_id == cat && !x.name.starts_with("dm-")).collect::<Vec<_>>(); v.sort_by_key(|x| (x.position, x.id)); v };
        let over = RwSignal::new(false);
        view! {
            <div class="dropzone" class:over=move || over.get()
                on:dragover=move |e| { e.prevent_default(); over.set(true) }
                on:dragleave=move |_| over.set(false)
                on:drop=move |e| {
                    e.prevent_default();
                    over.set(false);
                    let d = dragging.get_untracked();
                    if d != 0 { dragging.set(0); let n = untrack(list).iter().filter(|x| x.id != d).count(); move_to(d, cat, n as i32) }
                }>
            {match cat {
                None => view! { <div class="label">{title}</div> }.into_any(),
                Some(kid) => {
                    let cname = RwSignal::new(c.cats.get_untracked().into_iter().find(|k| k.id == kid).map(|k| k.name).unwrap_or_default());
                    view! {
                        <div class="cathead">
                            <I n="folder-cog" class="sm mute" />
                            <input aria-label="Nome da categoria" prop:value=move || cname.get() on:input=move |e| cname.set(event_target_value(&e))
                                on:change=move |_| spawn_local(async move { match c.api().rename_category(kid, cname.get_untracked().trim()).await { Ok(_) => load_channels(c).await, Err(e) => c.fail(e) } }) />
                            <button class="ib" title="Apagar categoria (os canais ficam sem categoria)" aria-label="Apagar categoria" on:click=move |_| {
                                if confirm.get_untracked() == -kid {
                                    confirm.set(0);
                                    spawn_local(async move { match c.api().delete_category(kid).await { Ok(_) => load_channels(c).await, Err(e) => c.fail(e) } });
                                } else { confirm.set(-kid) }
                            }>{move || if confirm.get() == -kid { view! { <I n="check" class="red" /> } } else { view! { <I n="trash" /> } }}</button>
                        </div>
                    }.into_any()
                }
            }}
            <div class="card">
                <Show when=move || list().is_empty()><div class="li mute small">"Arraste um canal para cá."</div></Show>
                <For each=list key=|ch| (ch.id, ch.name.clone(), ch.category_id, ch.position) children=move |ch| {
                    let id = ch.id;
                    let val = RwSignal::new(ch.name.clone());
                    let kind = ch.kind;
                    // vizinho anterior/seguinte na mesma categoria
                    let neighbour = move |dir: i32| -> Option<Id> {
                        let list: Vec<Channel> = list();
                        let i = list.iter().position(|x| x.id == id)? as i32 + dir;
                        list.get(usize::try_from(i).ok()?).map(|x| x.id)
                    };
                    view! {
                        <div class="ro" draggable="true"
                            on:dragstart=move |e| { dragging.set(id); if let Some(dt) = e.data_transfer() { let _ = dt.set_data("text/plain", &id.to_string()); dt.set_effect_allowed("move") } }
                            on:dragend=move |_| dragging.set(0)
                            on:dragover=move |e| e.prevent_default()
                            on:drop=move |e| { e.prevent_default(); e.stop_propagation(); let d = dragging.get_untracked(); if d != 0 { dragging.set(0); reorder(d, id) } }>
                            <span class="drag" title="Arraste para reordenar"><I n="grip-dots-vertical" class="sm" /></span>
                            <I n=if kind == ChannelKind::Text { "hash" } else { "volume" } class="sm mute" />
                            <input prop:value=move || val.get() on:input=move |e| val.set(event_target_value(&e))
                                on:change=move |_| { spawn_local(async move { if let Err(e) = c.api().rename_channel(id, val.get_untracked().trim()).await { c.fail(e) } }) } />
                            <button class="ib" aria-label="Subir" on:click=move |_| { if let Some(t) = neighbour(-1) { reorder(id, t) } }><I n="angle-small-up" /></button>
                            <button class="ib" aria-label="Descer" on:click=move |_| { if let Some(t) = neighbour(1) { reorder(id, t) } }><I n="angle-small-down" /></button>
                            <button class="ib" on:click=move |_| {
                                if confirm.get_untracked() == id {
                                    confirm.set(0);
                                    spawn_local(async move { if let Err(e) = c.api().delete_channel(id).await { c.fail(e) } });
                                } else { confirm.set(id) }
                            } aria-label="Apagar">{move || if confirm.get() == id { view! { <I n="check" class="red" /> } } else { view! { <I n="trash" /> } }}</button>
                        </div>
                    }
                } />
            </div>
            </div>
        }
    };
    let create = move |_: ()| {
        let Some(g) = c.guild.get_untracked() else { return };
        let n = new_name.get_untracked().trim().to_string();
        if n.is_empty() {
            return;
        }
        let k = new_kind.get_untracked();
        new_name.set(String::new());
        spawn_local(async move {
            let r = match k {
                1 => c.api().create_category(g.id, &n).await.map(|_| ()),
                2 => c.api().create_channel(g.id, &n, ChannelKind::Voice).await.map(|_| ()),
                _ => c.api().create_channel(g.id, &n, ChannelKind::Text).await.map(|_| ()),
            };
            match r { Ok(_) => load_channels(c).await, Err(e) => c.fail(e) }
        });
    };
    view! {
        <Show when=move || c.perm("manage_channels") fallback=move || view! { <p class="mute">"Você não tem permissão para editar canais."</p> }>
            {section(None, "SEM CATEGORIA".to_string())}
            <For each=move || { let mut k = c.cats.get(); k.sort_by_key(|x| (x.position, x.id)); k } key=|k| (k.id, k.name.clone()) children=move |k| section(Some(k.id), k.name.to_uppercase()) />
            // criar numa linha só: tipo (Texto | Voz | Categoria), nome e Criar
            <div class="card newrow">
                <div class="seg">
                    <button class:on=move || new_kind.get() == 0 on:click=move |_| new_kind.set(0)><I n="hash" class="sm" />"Texto"</button>
                    <button class:on=move || new_kind.get() == 2 on:click=move |_| new_kind.set(2)><I n="volume" class="sm" />"Voz"</button>
                    <button class:on=move || new_kind.get() == 1 on:click=move |_| new_kind.set(1)><I n="folder" class="sm" />"Categoria"</button>
                </div>
                <div class="nr-in">
                    <input placeholder=move || if new_kind.get() == 1 { "Nome da categoria" } else { "nome-do-canal" } prop:value=move || new_name.get() on:input=move |e| new_name.set(event_target_value(&e)) on:keydown=move |e| if e.key() == "Enter" { create(()) } />
                    <button class="btn" on:click=move |_| create(())><I n="plus" class="sm" />"Criar"</button>
                </div>
            </div>
        </Show>
    }
}

/// Cargos: criar, renomear, cor, permissões e apagar (cargos de dono/admin/membro ficam só para leitura).
#[component]
fn RolesTab(c: Ctx) -> impl IntoView {
    let open = RwSignal::new(0 as Id); // cargo aberto (-1 = novo)
    let name = RwSignal::new(String::new());
    let color = RwSignal::new("#5865f2".to_string());
    let sep = RwSignal::new(false);
    let men = RwSignal::new(false);
    let perms = RwSignal::new(Vec::<String>::new());
    let confirm = RwSignal::new(false);
    let rtab = RwSignal::new(0u8);
    let base = RwSignal::new(String::new());
    // o cargo Dono: só o Dono supremo mexe nas permissões dele
    let locked = move || base.get() == "owner" && !c.crown.get().is_some_and(|k| c.user.get().is_some_and(|u| u.id == k.user_id));
    // como o cargo estava ao abrir: serve para saber se há alteração não salva
    let orig = RwSignal::new((String::new(), String::new(), false, false, Vec::<String>::new()));
    let snap = move || { let mut p = perms.get(); p.sort(); (name.get(), color.get(), sep.get(), men.get(), p) };
    track_dirty(c, move || open.get() != 0 && snap() != orig.get());
    if let Some(Retab(n)) = use_context::<Retab>() {
        let first = std::cell::Cell::new(true);
        Effect::new(move |_| { n.track(); if !first.replace(false) { open.set(0) } });
    }
    let edit = move |r: Option<RoleDef>| {
        confirm.set(false);
        rtab.set(0);
        base.set(r.as_ref().map(|r| r.base.clone()).unwrap_or_default());
        match r {
            Some(r) => { open.set(r.id); name.set(r.name); color.set(r.color); sep.set(r.separate); men.set(r.mentionable); perms.set(r.perms) }
            None => { open.set(-1); name.set(String::new()); color.set("#5865f2".into()); sep.set(false); men.set(false); perms.set(vec!["admin_tab_overview".into()]) }
        }
        orig.set(snap_now(name, color, sep, men, perms));
    };
    let save = move |_| {
        let id = open.get_untracked();
        let req = RoleReq { name: name.get_untracked().trim().to_string(), color: Some(color.get_untracked()), perms: perms.get_untracked(), separate: Some(sep.get_untracked()), mentionable: Some(men.get_untracked()) };
        if req.name.is_empty() { return c.fail("Dê um nome ao cargo.".to_string()) }
        spawn_local(async move {
            match c.api().role_save(if id > 0 { Some(id) } else { None }, &req).await {
                Ok(_) => { open.set(0); load_members(c).await }
                Err(e) => c.fail(e),
            }
        });
    };
    let del = move |_| {
        if !confirm.get_untracked() { return confirm.set(true) }
        let id = open.get_untracked();
        spawn_local(async move {
            match c.api().role_delete(id).await { Ok(_) => { open.set(0); load_members(c).await } Err(e) => c.fail(e) }
        });
    };
    view! {
        <Show when=move || open.get() == 0 fallback=move || view! {
            // abas como no app de PC: Personalização, Gerais, Administrativas, VIP
            <div class="seg">
                {["Personalização", "Gerais", "Administrativas", "VIP"].into_iter().enumerate().map(|(i, l)| view! {
                    <button class:on=move || rtab.get() == i as u8 on:click=move |_| rtab.set(i as u8)>{l}</button>
                }).collect_view()}
            </div>
            {move || match rtab.get() {
                0 => view! {
                    <div class="card" style="padding:12px">
                        <label class="field"><span>"Nome do cargo"</span><input placeholder="Ex.: Amigo" prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></label>
                        <ColorPick label="Cor" v=color />
                        <div class="li"><b>"Mostrar separado na lista de membros"</b><Toggle on=sep /></div>
                        <div class="li"><b>"Permitir mencionar este cargo"<small>"Qualquer pessoa pode marcar @cargo no chat e quem tem o cargo é avisado."</small></b><Toggle on=men /></div>
                    </div>
                }.into_any(),
                t => {
                    let hint = match t { 1 => "O dia a dia de quem tem o cargo.", 2 => "Poder sobre o servidor e sobre outras pessoas. Libere com cuidado.", _ => "Mimos e vantagens extras." };
                    let row = move |p: Perm, sub: bool| {
                        let (k, l) = (p.as_str().to_string(), p.label());
                        let k2 = k.clone();
                        view! {
                            <div class="li" class:psub=sub><b>{l}</b>
                                <button class="toggle" class:on=move || perms.get().contains(&k) aria-label=l disabled=locked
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
                        {locked().then(|| view! { <p class="hint">"Só o Dono supremo muda as permissões do cargo Dono."</p> })}
                        <p class="hint">{hint}</p>
                        <div class="card">
                            {(t == 2).then(|| view! {
                                {row(Perm::AdminPanel, false)}
                                // as abas do painel só aparecem com "Ver o painel de administração" ligado
                                <Show when=move || perms.get().iter().any(|x| x == "admin_panel")>
                                    {Perm::ALL.into_iter().filter(|p| p.is_tab()).map(|p| row(p, true)).collect_view()}
                                </Show>
                            })}
                            {Perm::ALL.into_iter().filter(move |p| *p != Perm::AdminPanel && !p.is_tab() && perm_group(*p) == t).map(|p| row(p, false)).collect_view()}
                        </div>
                    }.into_any()
                }
            }}
            <button class="btn" on:click=save>"Salvar cargo"</button>
            <Show when=move || { let o = open.get(); o > 3 }><button class="btn danger" style="margin-top:8px" on:click=del>{move || if confirm.get() { "Toque de novo para apagar" } else { "Apagar cargo" }}</button></Show>
            <button class="link" style="margin:14px auto;display:block" on:click=move |_| guard(c, move || open.set(0))>"Voltar à lista"</button>
        }>
            <div class="card">
                <For each=move || { let mut r = c.roles.get(); r.sort_by_key(|x| (x.position, x.id)); r } key=|r| (r.id, r.name.clone(), r.color.clone(), r.members) children=move |r| {
                    let base = !r.base.is_empty();
                    let rid = r.id;
                    // pega o cargo como está agora (a linha não é refeita quando só as permissões mudam)
                    view! {
                        <button class="li" on:click=move |_| edit(c.roles.get_untracked().into_iter().find(|x| x.id == rid))>
                            <span class="ic" style=format!("background:{}", r.color)></span>
                            <b>{r.name.clone()}<small>{format!("{} pessoa(s){}", r.members, if base { " · cargo base" } else { "" })}</small></b>
                            <I n="angle-right" class="sm go" />
                        </button>
                    }
                } />
            </div>
            <button class="btn" on:click=move |_| edit(None)><I n="plus" class="sm" />"Novo cargo"</button>
        </Show>
    }
}

/// Botão que pede um segundo toque para confirmar (ações que não dá para desfazer).
#[component]
fn Confirm(#[prop(into)] label: String, #[prop(optional)] danger: bool, on: Callback<()>) -> impl IntoView {
    let armed = RwSignal::new(false);
    let l2 = label.clone();
    view! {
        <button class="btn sm auto" class:alt=!danger class:danger=danger on:click=move |_| {
            if armed.get_untracked() { armed.set(false); on.run(()) } else {
                armed.set(true);
                spawn_local(async move { gloo_timers::future::TimeoutFuture::new(4000).await; let _ = armed.try_set(false); });
            }
        }>{move || if armed.get() { "Toque de novo para confirmar".to_string() } else { l2.clone() }}</button>
    }
}

fn when(ms: i64) -> String {
    if ms <= 0 { "—".into() } else { format!("{} {}", date(ms as f64), hm(ms as f64, true)) }
}

fn bytes(n: i64) -> String {
    let n = n as f64;
    if n >= 1e9 { format!("{:.1} GB", n / 1e9) } else if n >= 1e6 { format!("{:.1} MB", n / 1e6) } else { format!("{:.0} KB", (n / 1e3).max(1.0)) }
}

/// Membros: lista de contas; tocar abre os detalhes com cargos e ações.
#[component]
fn MembersTab(c: Ctx) -> impl IntoView {
    let users = RwSignal::new(Vec::<AdminUser>::new());
    let open = RwSignal::new(String::new());
    let (q, set_q) = signal(String::new());
    let reload = move || spawn_local(async move {
        match c.api().admin_users().await { Ok(v) => users.set(v), Err(e) => c.fail(e) }
    });
    reload();
    on_tick(c, reload);
    let put = move |u: AdminUser| users.update(|v| if let Some(x) = v.iter_mut().find(|x| x.user.id == u.user.id) { *x = u });
    let list = move || {
        let q = q.get().to_lowercase();
        let mut v: Vec<AdminUser> = users.get().into_iter().filter(|u| q.is_empty() || u.user.display_name.to_lowercase().contains(&q) || u.user.username.to_lowercase().contains(&q)).collect();
        v.sort_by_key(|u| (u.disabled, u.user.role != Role::Owner, u.user.display_name.to_lowercase()));
        v
    };
    view! {
        <label class="search"><I n="search" class="sm" /><input placeholder="Buscar conta" on:input=move |e| set_q.set(event_target_value(&e)) /></label>
        <div class="card">
            <For each=list key=|u| (u.user.id, u.disabled, u.roles.clone(), u.two_factor, u.user.display_name.clone()) children=move |u| {
                let name = u.user.username.clone();
                let owner = u.user.role == Role::Owner;
                let uid = u.user.id;
                view! {
                    <button class="li" class:dim=u.disabled on:click=move |_| open.set(name.clone())>
                        <Av c=c id=uid name=u.user.display_name.clone() size=36 status=true />
                        <b><CName c=c id=uid name=u.user.display_name.clone() /><small>{format!("@{}{}{}", u.user.username, if owner { " · Dono" } else { "" }, if u.disabled { " · desativada" } else { "" })}</small></b>
                        <I n="angle-right" class="sm go" />
                    </button>
                }
            } />
        </div>
        {move || {
            let o = open.get();
            users.get_untracked().into_iter().find(|u| !o.is_empty() && u.user.username == o).map(|u| view! {
                <UserWin c=c u=u put=Callback::new(put) reload=Callback::new(move |_| reload()) open=open />
            })
        }}
    }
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

/// Janela da conta (Administração > Membros), igual à do app de PC:
/// banner, foto, nome com "Ativa/Desativada" e as abas Perfil, Cargos, Ações e Atividade.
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
    let manageable = me_owner || !target_owner;
    let can_edit = c.perm("edit_users") && (is_self || manageable);
    let can_disable = c.perm("disable_users") && !is_self && manageable;
    let can_delete = c.perm("delete_users") && !is_self && manageable;
    let me_id = me.as_ref().map(|m| m.id).unwrap_or(0);
    // mesma regra do servidor: ninguém mexe nos próprios cargos, só o Dono supremo; e ninguém mexe nos dele
    let supreme = c.crown.get_untracked().map(|k| k.user_id).unwrap_or(0);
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
    let msg = RwSignal::new((true, String::new()));
    // confirmação: (título, texto, botão, ação)
    let ask = RwSignal::new(None::<(&'static str, String, &'static str, u8)>);
    // fechar a janela com nome, e-mail ou descrição alterados pergunta antes
    track_dirty(c, move || {
        let o = cur.get();
        f_user.get().trim() != o.user.username || f_nick.get().trim() != o.user.display_name
            || f_email.get().trim() != o.email.clone().unwrap_or_default() || f_bio.get().trim() != o.bio
    });
    let close = move || guard(c, move || open.set(String::new()));
    let now = now() as i64;
    let when = move |t: i64| format!("{} às {} · {}", date(t as f64), hm(t as f64, true), ago(now - t));
    let uid = u.user.id;
    let roles_txt = {
        let names: Vec<String> = crate::profile::my_roles(c, uid).into_iter().map(|r| r.name).collect();
        if names.is_empty() { if target_owner { "Dono".to_string() } else { "Sem cargo".to_string() } } else { names.join(", ") }
    };
    let online = move || c.members.get().iter().any(|m| m.user.id == uid && m.online);
    let save = {
        let n = uname.clone();
        move |_| {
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
                    Ok(v) => { cur.set(v.clone()); put.run(v); msg.set((true, "Salvo.".into())); load_members(c).await; }
                    Err(e) => msg.set((false, e)),
                }
                busy.set(false);
            });
        }
    };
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
    let name_u = u.user.display_name.clone();
    let at = format!("{} (@{})", u.user.display_name, u.user.username);
    let (at1, at2, at3, at4) = (at.clone(), at.clone(), name_u.clone(), at.clone());
    // como no app de PC: todos os cargos (Dono, Admin e Membro inclusive); quem não é Dono só vê os que não dão mais do que ele tem
    let roles = move || {
        let mine = c.perms.get();
        let mut r: Vec<RoleDef> = c.roles.get().into_iter().filter(|r| me_owner || r.perms.iter().all(|p| mine.contains(p))).collect();
        r.sort_by_key(|r| (r.position, r.id));
        r
    };
    let rn = uname.clone();
    let tap = RwSignal::new(0u8); // 1 banner, 2 foto: a câmera aparece no toque (celular)
    let (dm_u, dm_n) = (uname.clone(), u.user.display_name.clone());
    view! {
        <div class="mshade" on:click=move |_| close()>
            <div class="modal ucard" on:click=|e| e.stop_propagation()>
                <div class="ubanner"><crate::profile::Banner c=c id=uid />
                    {can_edit.then(|| { let n = uname.clone(); view! { <button class="ovb" class:tap=move || tap.get() == 1 on:click=move |_| { let n = n.clone(); tap.set(1); spawn_local(async move { admin_img(c, n, "banner").await; tap.set(0) }) } aria-label="Trocar banner" title="Trocar banner"><span class="ovl"><I n="photo-camera" /></span></button> } })}</div>
                <button class="ib x" on:click=move |_| close() aria-label="Fechar"><I n="close" class="sm" /></button>
                <div class="uhead">
                    <div class="uav"><Av c=c id=uid name=u.user.display_name.clone() size=92 status=true />
                        {can_edit.then(|| { let n = uname.clone(); view! { <button class="ovb av" class:tap=move || tap.get() == 2 on:click=move |_| { let n = n.clone(); tap.set(2); spawn_local(async move { admin_img(c, n, "avatar").await; tap.set(0) }) } aria-label="Trocar foto" title="Trocar foto"><span class="ovl"><I n="photo-camera" /></span></button> } })}</div>
                    <div class="unm">
                        <div class="row"><b>{move || view! { <CName c=c id=uid name=cur.get().user.display_name /> }}</b>
                            <span class="badge" class:off=move || cur.get().disabled>{move || if cur.get().disabled { "Desativada" } else { "Ativa" }}</span></div>
                        <small>{move || {
                            let a = act.get();
                            let st = if online() { "  ·  online".to_string() } else { a.and_then(|a| a.last_online).map(|t| format!("  ·  visto {}", ago(now - t))).unwrap_or_default() };
                            format!("@{}  ·  {}{}", cur.get().user.username, roles_txt, st)
                        }}</small>
                    </div>
                </div>
                <nav class="utabs">
                    {move || tabs().into_iter().map(|(i, t)| view! {
                        <button class:on=move || tab.get() == i on:click=move |_| tab.set(i)>{t}</button>
                    }).collect_view()}
                </nav>
                <div class="ubody">
                    <Show when=move || tab.get() == 0>
                        <div class="ugrid">
                            <label class="field"><span>"Nome único (usado para entrar)"</span><input placeholder="usuario" prop:disabled=!can_edit prop:value=move || f_user.get() on:input=move |e| f_user.set(event_target_value(&e)) /></label>
                            <label class="field"><span>"Apelido (nome mostrado)"</span><input placeholder="Apelido" prop:disabled=!can_edit prop:value=move || f_nick.get() on:input=move |e| f_nick.set(event_target_value(&e)) /></label>
                        </div>
                        <label class="field"><span>"E-mail"</span><input type="email" placeholder="pessoa@exemplo.com" prop:disabled=!can_edit prop:value=move || f_email.get() on:input=move |e| f_email.set(event_target_value(&e)) /></label>
                        <label class="field"><span>"Descrição (até 190 letras)"</span><input maxlength="190" placeholder="Sem descrição" prop:disabled=!can_edit prop:value=move || f_bio.get() on:input=move |e| f_bio.set(event_target_value(&e)) /></label>
                        {(!can_edit).then(|| view! { <p class="hint">"Você não pode editar esta conta."</p> })}
                        {can_edit.then(|| view! { <p class="hint">"Para trocar a foto ou o banner, toque neles."</p> })}
                    </Show>
                    <Show when=move || tab.get() == 1>
                        <div class="utitle">"CARGOS"</div>
                        {move || { let r = roles(); r.is_empty().then(|| view! { <p class="hint">"Nenhum cargo disponível para você."</p> }) }}
                        {(!can_roles).then(|| view! { <p class="hint">{if is_self { "Só o Dono supremo muda os próprios cargos." } else { "Você não pode mudar os cargos desta conta." }}</p> })}
                        <For each=roles key=|r| r.id children={let rn = rn.clone(); move |r| {
                            let rid = r.id;
                            let has = move || cur.get().roles.contains(&rid);
                            let col = if r.color.is_empty() { "var(--text)".to_string() } else { r.color.clone() };
                            let n = rn.clone();
                            view! {
                                <button class="urole" prop:disabled=!can_roles on:click=move |_| {
                                    let n = n.clone();
                                    let on = !has();
                                    spawn_local(async move { match c.api().assign_role(&n, rid, on).await { Ok(v) => { cur.set(v.clone()); put.run(v); load_members(c).await } Err(e) => c.fail(e) } });
                                }>
                                    <i style=format!("background:{col}")></i><b style=format!("color:{col}")>{r.name.clone()}</b>
                                    <span class="cbox" class:on=has>{move || has().then(|| view! { <I n="check" class="xs" /> })}</span>
                                </button>
                            }
                        }} />
                    </Show>
                    <Show when=move || tab.get() == 2>
                        {(!can_reset && !can_disable && !can_delete).then(|| view! { <p class="hint">"Nenhuma ação disponível para você nesta conta."</p> })}
                        {can_reset.then(|| { let (a1, a2) = (at1.clone(), at2.clone()); view! {
                            <div class="utitle">"AÇÕES NA CONTA"</div>
                            <div class="tiles">
                                <button class="tile2" on:click=move |_| ask.set(Some(("Resetar senha", format!("Resetar a senha de {a1}? Uma senha temporária é enviada para o e-mail da conta, a pessoa é desconectada de todos os aparelhos e precisa criar uma senha nova ao entrar."), "Resetar senha", 1)))>
                                    <I n="key" /><b>"Resetar senha"</b><small>"Manda uma senha temporária por e-mail e desconecta a pessoa."</small></button>
                                <button class="tile2" on:click=move |_| ask.set(Some(("Resetar 2FA", format!("Desligar a verificação em duas etapas de {a2}? Use quando a pessoa perdeu o celular. Ela é desconectada de todos os aparelhos; se o cargo exigir, ativa de novo ao entrar."), "Resetar 2FA", 2)))>
                                    <I n="shield" /><b>"Resetar 2FA"</b><small>"Para quem perdeu o celular da verificação em duas etapas."</small></button>
                            </div>
                            <p class="hint">"Sempre pede confirmação antes de executar."</p>
                        } })}
                        {(can_disable || can_delete).then(|| { let (a3, a4) = (at3.clone(), at4.clone()); view! {
                            <div class="danger">
                                <div class="dt">"ZONA DE PERIGO"</div>
                                <div class="tiles">
                                    {can_disable.then(|| { let a3 = a3.clone(); view! {
                                        <button class="tile2 red sm" on:click=move |_| if cur.get_untracked().disabled { ask.set(Some(("Reativar conta", format!("Reativar a conta de {a3}? A pessoa volta a conseguir entrar."), "Reativar", 3))) } else { ask.set(Some(("Desativar conta", format!("Desativar a conta de {a3}? A pessoa é desconectada e não consegue entrar até ser reativada."), "Desativar", 3))) }>
                                            <I n="ban" /><b>{move || if cur.get().disabled { "Reativar conta" } else { "Desativar conta" }}</b></button>
                                    } })}
                                    {can_delete.then(|| { let a4 = a4.clone(); view! {
                                        <button class="tile2 red sm" on:click=move |_| ask.set(Some(("Excluir conta", format!("Excluir a conta de {a4}? As mensagens dos canais ficam, com o autor \"removido\"; as conversas diretas e os arquivos da pessoa são apagados. Não tem como desfazer."), "Excluir", 4)))>
                                            <I n="trash" /><b>"Excluir conta"</b></button>
                                    } })}
                                </div>
                            </div>
                        } })}
                    </Show>
                    <Show when=move || tab.get() == 4>
                        <CrownTab c=c crown=crown />
                    </Show>
                    <Show when=move || tab.get() == 5>
                        <DmTab c=c uname=dm_u.clone() name=dm_n.clone() can_remote=can_remote act=act />
                    </Show>
                    <Show when=move || tab.get() == 3>
                        {move || act.get().map(|a| {
                            let created = cur.get_untracked().created_at;
                            view! {
                                <div class="utitle">"TEMPO"</div>
                                <div class="kv"><span>"Conta criada no Novinho"</span><b>{if created > 0 { when(created) } else { "—".into() }}</b></div>
                                <div class="kv"><span>"Última vez online"</span><b>{if a.online { "Online agora".to_string() } else { a.last_online.map(when).unwrap_or_else(|| "Nunca".into()) }}</b></div>
                                {
                                    // só no site: por onde a pessoa entrou por último
                                    let (ic, t) = match a.last_platform.as_str() {
                                        "mobile" => (Some("mobile"), "Site no celular"),
                                        "pc" => (Some("laptop"), "Site no computador"),
                                        "web" => (Some("laptop"), "Site (navegador)"),
                                        "app" => (Some("screen"), "App de PC"),
                                        _ => (None, "Sem registro"),
                                    };
                                    view! { <div class="kv"><span>"Último acesso por"</span><b class="kvi">{ic.map(|n| view! { <I n=n class="xs" /> })}{t}</b></div> }
                                }
                                <div class="utitle">"USO"</div>
                                <div class="kv"><span>"Mensagens enviadas"</span><b>{thousands(a.messages)}</b></div>
                                <div class="kv"><span>"Fotos e arquivos enviados"</span><b>{if a.files > 0 { format!("{} ({})", thousands(a.files), bytes(a.file_bytes)) } else { "0".into() }}</b></div>
                                <div class="kv"><span>"Tempo em chamada"</span><b>{call_time(a.call_seconds)}</b></div>
                                {a.can_invite.then(|| view! {
                                    <div class="utitle">"CONVITES"</div>
                                    <div class="kv"><span>"Pessoas que convidou"</span><b>{a.invited.len()}</b></div>
                                    {a.invited.iter().map(|i| {
                                        // com a foto de quem entrou, como no app de PC
                                        let id = c.members.get_untracked().iter().find(|m| m.user.username.eq_ignore_ascii_case(&i.username)).map(|m| m.user.id);
                                        view! { <div class="kv sub inv-p">{id.map(|id| view! { <Av c=c id=id name=i.name.clone() size=26 /> })}<span>{i.name.clone()}</span><small>{format!("entrou em {}", date(i.at as f64))}</small></div> }
                                    }).collect_view()}
                                    <div class="kv"><span>"Convidado por"</span><b>{a.invited_by.clone().unwrap_or_else(|| "Sem registro (conta antiga)".into())}</b></div>
                                })}
                                <div class="utitle">"SEGURANÇA"</div>
                                <div class="kv"><span>"Aparelhos conectados agora"</span><b>{a.sessions}</b></div>
                                <div class="kv"><span>"Verificação em duas etapas"</span><b class:ok=a.two_factor>{if a.two_factor { "Ativa" } else { "Desligada" }}</b></div>
                                <p class="hint">"O histórico de quem fez o quê com esta conta está na aba Logs."</p>
                            }
                        })}
                    </Show>
                </div>
                <Show when=move || !msg.get().1.is_empty()><p class="umsg" class:bad=move || !msg.get().0>{move || msg.get().1}</p></Show>
                <Show when=move || tab.get() == 0>
                    <div class="ufoot">
                        <button class="btn alt" on:click=move |_| close()>"Fechar"</button>
                        {can_edit.then(|| { let save = save.clone(); view! { <button class="btn" prop:disabled=move || busy.get() on:click=save>{move || if busy.get() { "Salvando…" } else { "Salvar" }}</button> } })}
                    </div>
                </Show>
                {move || ask.get().map(|(t, txt, b, a)| { let run = run.clone(); view! {
                    <div class="mshade in" on:click=move |e| { e.stop_propagation(); ask.set(None) }>
                        <div class="modal confirm" on:click=|e| e.stop_propagation()>
                            <h3>{t}</h3><p>{txt}</p>
                            <div class="ufoot"><button class="btn alt" on:click=move |_| ask.set(None)>"Cancelar"</button><button class=if b == "Reativar" { "btn" } else { "btn red" } on:click=move |_| run(a)>{b}</button></div>
                        </div>
                    </div>
                } })}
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
    view! {
        <div class="utitle">"COROA DO DONO (AS PESSOAS VEEM SÓ \"DONO\")"</div>
        <p class="hint">"Onde ela aparece, em todo o app:"</p>
        <div class="cpos">
            {[("after", "Depois do nome"), ("before", "Antes do nome"), ("photo", "Na foto")].into_iter().map(|(k, l)| view! {
                <button class:on=move || pos() == k on:click=move |_| save(icon(), k.to_string())>{l}</button>
            }).collect_view()}
        </div>
        <p class="hint">"Ícone:"</p>
        <div class="cicons">
            {["crown", "star", "diamond", "bolt", "heart"].into_iter().map(|k| view! {
                <button class:on=move || icon() == k on:click=move |_| save(k.to_string(), pos()) aria-label=k><I n=k /></button>
            }).collect_view()}
            <button class="hide" class:on=move || icon().is_empty() on:click=move |_| save(String::new(), pos())>"Ocultar"</button>
        </div>
        <p class="hint">"Vale na hora para todo mundo. Só você vê e muda isto."</p>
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
        {can_remote.then(|| view! {
            {move || if act.get().is_some_and(|a| a.remote_locked) {
                view! { <p class="okt">"Donos sempre podem pedir."</p> }.into_any()
            } else {
                view! {
                    <div class="swrow"><b>"Acesso remoto"</b><Toggle on=remote after=set_remote /></div>
                    <p class="hint">"Desligado, a pessoa não vê \"Acesso remoto\", mas pode aceitar pedidos dos outros."</p>
                }.into_any()
            }}
        })}
        {move || access.get().map(|a| view! {
            <div class="swrow"><b>"Mensagens diretas"</b>{(!a.locked).then(|| view! { <Toggle on=dm_on after=set_dm /> })}</div>
            {a.locked.then(|| view! { <p class="hint">{if a.allowed { "Sempre liberado para esta pessoa." } else { "Sem permissão pelo cargo." }}</p> })}
        })}
        <Show when=move || access.get().is_some_and(|a| a.allowed)>
            <p class="hint">"Conversas: bloqueios e fixado. As mensagens não aparecem aqui."</p>
            <Show when=move || rows.get().is_empty()><p class="hint">"Ninguém mais pode usar mensagens diretas."</p></Show>
            <For each=move || rows.get() key=|r| (r.user.id, r.pinned, r.blocked, r.disabled) children={let (u3, l3) = (u3.clone(), l3.clone()); move |r| {
                let status = if r.disabled { "Conta desativada" } else if r.blocked { "Bloqueado por este membro" } else if r.blocked_by_other { "Bloqueou este membro" } else if r.pinned { "Fixado no topo" } else { "Normal" };
                let other = r.user.username.clone();
                let set = { let (u, o, l) = (u3.clone(), other.clone(), l3.clone()); move |what: &'static str, on: bool| { let (u, o, l) = (u.clone(), o.clone(), l.clone()); spawn_local(async move { match c.api().member_dm_set(&u, &o, what, on).await { Ok(_) => l(), Err(e) => c.fail(e) } }) } };
                let set2 = set.clone();
                let (pinned, blocked) = (r.pinned, r.blocked);
                let oname = r.user.display_name.clone();
                view! {
                    <div class="dmrow" class:dim=r.disabled>
                        <Av c=c id=r.user.id name=r.user.display_name.clone() size=32 />
                        <b>{r.user.display_name.clone()}<small>{status}</small></b>
                        <div class="dmacts">
                            {(!r.disabled).then(|| view! {
                                <button class="btn alt sm auto" on:click=move |_| set("pin", !pinned)>{if pinned { "Desafixar" } else { "Fixar" }}</button>
                                <button class="btn alt sm auto" on:click=move |_| set2("block", !blocked)>{if blocked { "Desbloquear" } else { "Bloquear" }}</button>
                            })}
                            <button class="btn danger sm auto" on:click={let o = other.clone(); move |_| ask.set(Some((oname.clone(), o.clone())))}>"Resetar"</button>
                        </div>
                    </div>
                }
            }} />
        </Show>
        {move || ask.get().map(|(oname, other)| { let (u, l) = (u4.clone(), l4.clone()); let me = name.clone(); view! {
            <div class="mshade in" on:click=move |e| { e.stop_propagation(); ask.set(None) }>
                <div class="modal confirm" on:click=|e| e.stop_propagation()>
                    <h3>{format!("Zerar a DM entre {me} e {oname}?")}</h3>
                    <p>"Apaga de vez mensagens, fotos e anexos dos dois, inclusive da Galeria e da Lixeira. Tira o fixado. As outras conversas ficam iguais. Não dá para desfazer."</p>
                    <div class="ufoot"><button class="btn alt" on:click=move |_| ask.set(None)>"Cancelar"</button>
                        <button class="btn red" on:click=move |_| { let (u, o, l) = (u.clone(), other.clone(), l.clone()); ask.set(None); spawn_local(async move { match c.api().member_dm_reset(&u, &o).await { Ok(_) => { c.ok("DM zerada."); l() } Err(e) => c.fail(e) } }) }>"Apagar tudo"</button></div>
                </div>
            </div>
        } })}
    }
}

/// Convites: ativos e encerrados; criar (vários usos ou único por e-mail) e revogar.
#[component]
fn InvitesTab(c: Ctx) -> impl IntoView {
    let closed = RwSignal::new(false);
    let list = RwSignal::new(Vec::<AdminInvite>::new());
    let uses = RwSignal::new("5".to_string());
    let email = RwSignal::new(String::new());
    let days = RwSignal::new("7".to_string());
    // 0 vários usos, 1 único por e-mail, 2 temporário (a conta some depois de algumas horas)
    let mode = RwSignal::new(0u8);
    let tuses = RwSignal::new("1".to_string());
    let tdays = RwSignal::new("1".to_string());
    let hours = RwSignal::new("2".to_string());
    let last = RwSignal::new(String::new());
    // como terminou o envio por e-mail: (deu certo?, texto)
    let mailed = RwSignal::new((true, String::new()));
    let busy = RwSignal::new(false);
    let reload = move || spawn_local(async move {
        match c.api().invites(closed.get_untracked()).await { Ok(v) => list.set(v), Err(e) => c.fail(e) }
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
            _ => CreateInviteReq { uses: uses.get_untracked().parse().ok(), email: None, days: None, send: false, account_hours: None },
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
                    last.set(r.code); email.set(String::new()); closed.set(false); reload()
                }
                Err(e) => c.fail(e),
            }
            busy.set(false);
        });
    };
    view! {
        <div class="card pad">
                <div class="seg">
                    <button class:on=move || mode.get() == 0 on:click=move |_| mode.set(0)>"Vários usos"</button>
                    <button class:on=move || mode.get() == 1 on:click=move |_| mode.set(1)>"Por e-mail"</button>
                    <button class:on=move || mode.get() == 2 on:click=move |_| mode.set(2)>"Temporário"</button>
                </div>
                {move || match mode.get() {
                    1 => view! {
                        <label class="field"><span>"E-mail de quem vai receber"</span><input type="email" prop:value=move || email.get() on:input=move |e| email.set(event_target_value(&e)) /></label>
                        <Stepper label="Vale por quantos dias" v=days min=1 max=365 />
                    }.into_any(),
                    2 => view! {
                        <p class="hint">"Quem entrar por este convite ganha uma conta que é apagada sozinha quando o tempo acaba."</p>
                        <Stepper label="A conta dura quantas horas (1 a 24)" v=hours min=1 max=24 />
                        <Stepper label="Quantas pessoas podem usar" v=tuses min=1 max=100 />
                        <Stepper label="O convite vale por quantos dias" v=tdays min=1 max=365 />
                    }.into_any(),
                    _ => view! {
                        <Stepper label="Quantas pessoas podem usar" v=uses min=1 max=100 />
                    }.into_any(),
                }}
                <button class="btn" disabled=move || busy.get() on:click=create><I n="plus" class="sm" />{move || match (busy.get(), mode.get()) { (true, 1) => "Enviando…", (true, _) => "Criando…", (_, 1) => "Enviar convite", _ => "Criar convite" }}</button>
                <Show when=move || !mailed.get().1.is_empty()><p style="margin-top:12px" class:msg-ok=move || mailed.get().0 class:msg-err=move || !mailed.get().0>{move || mailed.get().1}</p></Show>
                <Show when=move || !last.get().is_empty()>
                    <div class="newlink"><small>{move || if mailed.get().0 && !mailed.get().1.is_empty() { "Se precisar, o link é este:" } else { "Convite criado. Envie este link:" }}</small><b>{move || link(&last.get())}</b>
                        <button class="btn alt sm" on:click=move |_| copy_text(&link(&last.get_untracked()))><I n="copy" class="sm" />"Copiar link"</button></div>
                </Show>
            </div>
        <div class="seg"><button class:on=move || !closed.get() on:click=move |_| { closed.set(false); reload() }>"Ativos"</button><button class:on=move || closed.get() on:click=move |_| { closed.set(true); reload() }>"Encerrados"</button></div>
        <div class="card">
            <Show when=move || list.get().is_empty()><div class="li mute">{move || if closed.get() { "Nenhum convite encerrado." } else { "Nenhum convite ativo." }}</div></Show>
            <For each=move || list.get() key=|i| (i.code.clone(), i.uses_left, i.revoked_at) children=move |i| {
                let code = i.code.clone();
                let (c1, c2) = (code.clone(), code.clone());
                let used: Vec<String> = i.used_by.iter().map(|u| u.name.clone()).collect();
                let sub = format!("{}{}criado por {} em {}{}{}",
                    i.account_hours.map(|h| format!("Temporário · conta dura {h}h · ")).unwrap_or_default(),
                    i.email.as_ref().map(|e| format!("{e} · ")).unwrap_or_default(),
                    i.created_by_name, date(i.created_at as f64),
                    if i.max_uses > 0 { format!(" · {} de {} usos restantes", i.uses_left, i.max_uses) } else { format!(" · {} usos restantes", i.uses_left) },
                    i.expires_at.map(|e| format!(" · vence {}", date(e as f64))).unwrap_or_default());
                let rev = i.revoked_by.clone();
                view! {
                    <div class="li inv">
                        <I n="key" class="mute" />
                        <b><span class="code">{code.clone()}</span><small>{sub}</small>
                            {(!used.is_empty()).then(|| view! { <small>{format!("Usado por: {}", used.join(", "))}</small> })}
                            {rev.map(|r| view! { <small>{format!("Encerrado por {r}")}</small> })}</b>
                        <Show when=move || !closed.get()>
                            <button class="ib" title="Copiar link" aria-label="Copiar link" on:click={let c1 = c1.clone(); move |_| copy_text(&link(&c1))}><I n="copy" class="sm" /></button>
                            <Confirm label="Revogar" danger=true on=Callback::new({ let c2 = c2.clone(); move |_| { let k = c2.clone(); spawn_local(async move { match c.api().revoke_invite(&k).await { Ok(_) => reload(), Err(e) => c.fail(e) } }) } }) />
                        </Show>
                    </div>
                }
            } />
        </div>
    }
}

/// Logs: tudo, só administração ou só atividade; carrega de 50 em 50.
#[component]
fn LogsTab(c: Ctx) -> impl IntoView {
    let cat = RwSignal::new(String::new());
    let list = RwSignal::new(Vec::<AuditEntry>::new());
    let more = RwSignal::new(true);
    let load = move |reset: bool| spawn_local(async move {
        let before = if reset { None } else { list.get_untracked().last().map(|e| e.id) };
        match c.api().logs(&cat.get_untracked(), before).await {
            Ok(v) => { more.set(v.len() >= 50); if reset { list.set(v) } else { list.update(|l| l.extend(v)) } }
            Err(e) => c.fail(e),
        }
    });
    load(true);
    view! {
        <div class="seg">
            {[("", "Tudo"), ("admin", "Administração"), ("activity", "Atividade")].into_iter().map(|(k, l)| view! {
                <button class:on=move || cat.get() == k on:click=move |_| { cat.set(k.to_string()); load(true) }>{l}</button>
            }).collect_view()}
        </div>
        <div class="card">
            <For each=move || list.get() key=|e| e.id children=move |e| {
                let (title, det) = crate::logtext::describe_log(&e.action, &e.target, &e.detail);
                view! {
                    <div class="li log"><b><span>{title}</span><small>{format!("{} · {}{}", e.actor_name, when(e.ts), if det.is_empty() { String::new() } else { format!(" · {det}") })}</small></b></div>
                }
            } />
        </div>
        <Show when=move || more.get()><button class="btn alt" on:click=move |_| load(false)>"Carregar mais"</button></Show>
    }
}

/// Melhorias: anotar pedidos (bug, melhoria, urgente), apagar e fechar o lote.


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
