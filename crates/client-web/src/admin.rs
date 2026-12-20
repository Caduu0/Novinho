//! Administração > Servidor: abas Geral (nome e foto) e Canais.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;

use wasm_bindgen::prelude::*;

use crate::state::*;
use crate::ui::*;

/// As 10 abas do app de PC, na mesma ordem; cada uma depende da permissão da aba.
const TABS: [(&str, &str, &str); 10] = [
    ("Visão geral", "admin_tab_overview", "eye"),
    ("Membros", "admin_tab_members", "users"),
    ("Convites", "admin_tab_invites", "plus"),
    ("Cargos", "admin_tab_roles", "crown"),
    ("Logs", "admin_tab_logs", "file-text"),
    ("Servidor", "admin_tab_channels", "folder-cog"),
    ("Melhorias", "admin_tab_improve", "bulb"),
    ("Galeria", "admin_tab_gallery", "image"),
    ("Lixeira", "admin_tab_trash", "trash"),
    ("Saúde do Sistema", "admin_tab_health", "heart"),
];

#[component]
pub fn AdminServer(c: Ctx) -> impl IntoView {
    let allowed = move |i: usize| c.perm("admin_panel") && c.perm(TABS[i].1);
    let first = (0..TABS.len()).find(|i| allowed(*i)).unwrap_or(0);
    let tab = RwSignal::new(first);
    // só refaz a aba quando ela muda ou o acesso muda de verdade: recarregar permissões não fecha janelas abertas
    let cur = Memo::new(move |_| { let t = tab.get(); (t, allowed(t)) });
    view! {
        <div class="screen admin">
            <Top c=c title="Administração".to_string() back=Screen::Home />
            <nav class="atabs">
                {(0..TABS.len()).map(|i| view! {
                    <Show when=move || allowed(i)>
                        <button class:on=move || tab.get() == i on:click=move |_| tab.set(i)><I n=TABS[i].2 class="sm" />{TABS[i].0}</button>
                    </Show>
                }).collect_view()}
            </nav>
            <div class="scroll">
                {move || { let (t, ok) = cur.get(); if !ok { view! { <p class="mute center">"Você não tem acesso a esta aba."</p> }.into_any() } else { match t {
                    0 => view! { <Overview c=c /> }.into_any(),
                    1 => view! { <MembersTab c=c /> }.into_any(),
                    2 => view! { <InvitesTab c=c /> }.into_any(),
                    3 => view! { <RolesTab c=c /> }.into_any(),
                    4 => view! { <LogsTab c=c /> }.into_any(),
                    5 => view! { <ServerTab c=c /> }.into_any(),
                    6 => view! { <ImproveTab c=c /> }.into_any(),
                    7 => view! { <MediaTab c=c trash=false /> }.into_any(),
                    8 => view! { <MediaTab c=c trash=true /> }.into_any(),
                    _ => view! { <HealthTab c=c /> }.into_any(),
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
        <div class="seg"><button class:on=move || sub.get() == 0 on:click=move |_| sub.set(0)>"Geral"</button><button class:on=move || sub.get() == 1 on:click=move |_| sub.set(1)>"Canais"</button></div>
        {move || if sub.get() == 0 { view! { <General c=c /> }.into_any() } else { view! { <ChannelsTab c=c /> }.into_any() }}
    }
}

#[component]
fn General(c: Ctx) -> impl IntoView {
    let name = RwSignal::new(c.guild.get_untracked().map(|g| g.name).unwrap_or_default());
    let change = move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        spawn_local(async move {
            let r = pick_and_put(&format!("{}/guilds/{}/icon", c.base_url(), g.id), &c.tok(), "image/png,image/jpeg").await.as_string().unwrap_or_default();
            match r.as_str() {
                "cancel" => {}
                "" => {}
                e => c.fail(e.to_string()),
            }
        });
    };
    let save = move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        spawn_local(async move {
            match c.api().rename_guild(g.id, name.get_untracked().trim()).await {
                Ok(g) => {
                    c.guild.set(Some(g));
                    c.fail("Nome salvo.");
                }
                Err(e) => c.fail(e),
            }
        });
    };
    view! {
        <div class="card srvcard">
            <GuildIcon c=c size=72 />
            <Show when=move || c.perm("manage_server_icon")>
                <div class="srvpic"><button class="btn alt sm auto" on:click=change><I n="camera" class="sm" />"Trocar foto"</button><small class="mute">"PNG ou JPG, até 2 MB"</small></div>
            </Show>
        </div>
        <Show when=move || c.perm("manage_server")>
            <label class="field"><span>"Nome do servidor"</span><input prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></label>
            <button class="btn" on:click=save>"Salvar nome"</button>
        </Show>
    }
}

#[component]
fn ChannelsTab(c: Ctx) -> impl IntoView {
    let new_name = RwSignal::new(String::new());
    let new_voice = RwSignal::new(false);
    let new_cat = RwSignal::new(String::new());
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
    let create = move |_| {
        let Some(g) = c.guild.get_untracked() else { return };
        let n = new_name.get_untracked();
        if n.trim().is_empty() {
            return;
        }
        let kind = if new_voice.get_untracked() { ChannelKind::Voice } else { ChannelKind::Text };
        new_name.set(String::new());
        spawn_local(async move {
            if let Err(e) = c.api().create_channel(g.id, n.trim(), kind).await {
                c.fail(e)
            }
        });
    };
    view! {
        <Show when=move || c.perm("manage_channels") fallback=move || view! { <p class="mute">"Você não tem permissão para editar canais."</p> }>
            {section(None, "SEM CATEGORIA".to_string())}
            <For each=move || { let mut k = c.cats.get(); k.sort_by_key(|x| (x.position, x.id)); k } key=|k| (k.id, k.name.clone()) children=move |k| section(Some(k.id), k.name.to_uppercase()) />
            <div class="card" style="padding:12px">
                <label class="field"><span>"Novo canal"</span><input placeholder="nome-do-canal" prop:value=move || new_name.get() on:input=move |e| new_name.set(event_target_value(&e)) /></label>
                <div class="seg"><button class:on=move || !new_voice.get() on:click=move |_| new_voice.set(false)><I n="hash" class="sm" />"Texto"</button><button class:on=move || new_voice.get() on:click=move |_| new_voice.set(true)><I n="volume" class="sm" />"Voz"</button></div>
                <button class="btn" on:click=create><I n="plus" class="sm" />"Novo canal"</button>
            </div>
            <div class="card" style="padding:12px;margin-top:12px">
                <label class="field"><span>"Nova categoria"</span><input placeholder="Nome da categoria" prop:value=move || new_cat.get() on:input=move |e| new_cat.set(event_target_value(&e)) /></label>
                <button class="btn alt" on:click=move |_| {
                    let Some(g) = c.guild.get_untracked() else { return };
                    let n = new_cat.get_untracked().trim().to_string();
                    if n.is_empty() { return }
                    new_cat.set(String::new());
                    spawn_local(async move { match c.api().create_category(g.id, &n).await { Ok(_) => load_channels(c).await, Err(e) => c.fail(e) } });
                }><I n="plus" class="sm" />"Criar categoria"</button>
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
    let edit = move |r: Option<RoleDef>| {
        confirm.set(false);
        match r {
            Some(r) => { open.set(r.id); name.set(r.name); color.set(r.color); sep.set(r.separate); men.set(r.mentionable); perms.set(r.perms) }
            None => { open.set(-1); name.set(String::new()); color.set("#5865f2".into()); sep.set(false); men.set(false); perms.set(vec![]) }
        }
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
            <div class="card" style="padding:12px">
                <label class="field"><span>"Nome do cargo"</span><input prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></label>
                <label class="field"><span>"Cor"</span><input type="color" prop:value=move || color.get() on:input=move |e| color.set(event_target_value(&e)) /></label>
                <div class="li"><b>"Aparece separado na lista de membros"</b><Toggle on=sep /></div>
                <div class="li"><b>"Todos podem marcar @cargo"</b><Toggle on=men /></div>
            </div>
            <div class="label">"PERMISSÕES"</div>
            <div class="card">
                {Perm::ALL.iter().map(|p| { let (k, l) = (p.as_str().to_string(), p.label()); let k2 = k.clone(); view! {
                    <div class="li"><b>{l}</b>
                        <button class="toggle" class:on=move || perms.get().contains(&k) aria-label=l
                            on:click=move |_| perms.update(|v| if let Some(i) = v.iter().position(|x| *x == k2) { v.remove(i); } else { v.push(k2.clone()) })></button></div>
                } }).collect_view()}
            </div>
            <button class="btn" on:click=save>"Salvar cargo"</button>
            <Show when=move || { let o = open.get(); o > 3 }><button class="btn danger" style="margin-top:8px" on:click=del>{move || if confirm.get() { "Toque de novo para apagar" } else { "Apagar cargo" }}</button></Show>
            <button class="link" style="margin:14px auto;display:block" on:click=move |_| open.set(0)>"Voltar à lista"</button>
        }>
            <div class="card">
                <For each=move || { let mut r = c.roles.get(); r.sort_by_key(|x| (x.position, x.id)); r } key=|r| (r.id, r.name.clone(), r.color.clone(), r.members) children=move |r| {
                    let base = !r.base.is_empty();
                    let r2 = r.clone();
                    view! {
                        <button class="li" on:click=move |_| edit(Some(r2.clone()))>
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

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    async fn blob_url4(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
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
    let can_roles = c.perm("manage_roles") && manageable && !is_self;
    let can_reset = me_owner && !is_self && !target_owner;
    let me_id = me.as_ref().map(|m| m.id).unwrap_or(0);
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
    let close = move || open.set(String::new());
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
                        1 => { c.api().reset_password(&n).await?; c.fail("Senha temporária enviada para o e-mail da pessoa."); }
                        2 => { c.api().reset_2fa(&n).await?; c.fail("2FA resetado."); reload.run(()); }
                        3 => { let v = c.api().set_disabled(&n, !cur.get_untracked().disabled).await?; cur.set(v.clone()); put.run(v); load_members(c).await; }
                        _ => { c.api().delete_user(&n).await?; open.set(String::new()); reload.run(()); load_members(c).await; }
                    }
                    Ok(())
                }.await;
                if let Err(e) = r { c.fail(e) }
            });
        }
    };
    let run2 = run.clone();
    let name_u = u.user.display_name.clone();
    let at = format!("{} (@{})", u.user.display_name, u.user.username);
    let (at1, at2, at3, at4) = (at.clone(), at.clone(), name_u.clone(), at.clone());
    let roles = move || { let mut r: Vec<RoleDef> = c.roles.get().into_iter().filter(|r| r.base.is_empty()).collect(); r.sort_by_key(|r| r.position); r };
    let rn = uname.clone();
    let (dm_u, dm_n) = (uname.clone(), u.user.display_name.clone());
    view! {
        <div class="mshade" on:click=move |_| close()>
            <div class="modal ucard" on:click=|e| e.stop_propagation()>
                <div class="ubanner"><crate::profile::Banner c=c id=uid /></div>
                <button class="ib x" on:click=move |_| close() aria-label="Fechar"><I n="close" class="sm" /></button>
                <div class="uhead">
                    <div class="uav"><Av c=c id=uid name=u.user.display_name.clone() size=92 status=true /></div>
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
                        <p class="hint">"A foto e o banner só a própria pessoa troca, no perfil dela."</p>
                    </Show>
                    <Show when=move || tab.get() == 1>
                        <div class="utitle">"CARGOS"</div>
                        {move || { let r = roles(); r.is_empty().then(|| view! { <p class="hint">"Nenhum cargo disponível para você."</p> }) }}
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
                        {(can_disable || can_delete).then(|| { let (a3, a4) = (at3.clone(), at4.clone()); let run = run2.clone(); view! {
                            <div class="danger">
                                <div class="dt">"ZONA DE PERIGO"</div>
                                <div class="tiles">
                                    {can_disable.then(|| { let a3 = a3.clone(); let run = run.clone(); view! {
                                        <button class="tile2 red sm" on:click=move |_| if cur.get_untracked().disabled { run(3) } else { ask.set(Some(("Desativar conta", format!("Desativar a conta de {a3}? A pessoa é desconectada e não consegue entrar até ser reativada."), "Desativar", 3))) }>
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
                                <div class="utitle">"USO"</div>
                                <div class="kv"><span>"Mensagens enviadas"</span><b>{thousands(a.messages)}</b></div>
                                <div class="kv"><span>"Fotos e arquivos enviados"</span><b>{if a.files > 0 { format!("{} ({})", thousands(a.files), bytes(a.file_bytes)) } else { "0".into() }}</b></div>
                                <div class="kv"><span>"Tempo em chamada"</span><b>{call_time(a.call_seconds)}</b></div>
                                {a.can_invite.then(|| view! {
                                    <div class="utitle">"CONVITES"</div>
                                    <div class="kv"><span>"Pessoas que convidou"</span><b>{a.invited.len()}</b></div>
                                    {a.invited.iter().map(|i| view! { <div class="kv sub"><span>{i.name.clone()}</span><small>{format!("entrou em {}", date(i.at as f64))}</small></div> }).collect_view()}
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
                            <div class="ufoot"><button class="btn alt" on:click=move |_| ask.set(None)>"Cancelar"</button><button class="btn red" on:click=move |_| run(a)>{b}</button></div>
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
                        <button class="btn red" on:click=move |_| { let (u, o, l) = (u.clone(), other.clone(), l.clone()); ask.set(None); spawn_local(async move { match c.api().member_dm_reset(&u, &o).await { Ok(_) => { c.fail("DM zerada."); l() } Err(e) => c.fail(e) } }) }>"Apagar tudo"</button></div>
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
    let reload = move || spawn_local(async move {
        match c.api().invites(closed.get_untracked()).await { Ok(v) => list.set(v), Err(e) => c.fail(e) }
    });
    reload();
    on_tick(c, reload);
    let link = move |code: &str| format!("{}/app/convite/{code}", c.base_url());
    let create = move |_| {
        let req = match mode.get_untracked() {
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
        spawn_local(async move {
            match c.api().create_invite(&req).await {
                Ok(r) => { last.set(r.code); email.set(String::new()); closed.set(false); reload() }
                Err(e) => c.fail(e),
            }
        });
    };
    view! {
        <Show when=move || !closed.get()>
            <div class="card pad">
                <div class="seg">
                    <button class:on=move || mode.get() == 0 on:click=move |_| mode.set(0)>"Vários usos"</button>
                    <button class:on=move || mode.get() == 1 on:click=move |_| mode.set(1)>"Por e-mail"</button>
                    <button class:on=move || mode.get() == 2 on:click=move |_| mode.set(2)>"Temporário"</button>
                </div>
                {move || match mode.get() {
                    1 => view! {
                        <label class="field"><span>"E-mail de quem vai receber"</span><input type="email" prop:value=move || email.get() on:input=move |e| email.set(event_target_value(&e)) /></label>
                        <label class="field"><span>"Vale por quantos dias"</span><input type="number" min="1" max="365" prop:value=move || days.get() on:input=move |e| days.set(event_target_value(&e)) /></label>
                    }.into_any(),
                    2 => view! {
                        <p class="hint">"Quem entrar por este convite ganha uma conta que é apagada sozinha quando o tempo acaba."</p>
                        <label class="field"><span>"A conta dura quantas horas (1 a 24)"</span><input type="number" min="1" max="24" prop:value=move || hours.get() on:input=move |e| hours.set(event_target_value(&e)) /></label>
                        <label class="field"><span>"Quantas pessoas podem usar"</span><input type="number" min="1" max="100" prop:value=move || tuses.get() on:input=move |e| tuses.set(event_target_value(&e)) /></label>
                        <label class="field"><span>"O convite vale por quantos dias"</span><input type="number" min="1" max="365" prop:value=move || tdays.get() on:input=move |e| tdays.set(event_target_value(&e)) /></label>
                    }.into_any(),
                    _ => view! {
                        <label class="field"><span>"Quantas pessoas podem usar"</span><input type="number" min="1" max="100" prop:value=move || uses.get() on:input=move |e| uses.set(event_target_value(&e)) /></label>
                    }.into_any(),
                }}
                <button class="btn" on:click=create><I n="plus" class="sm" />"Criar convite"</button>
                <Show when=move || !last.get().is_empty()>
                    <div class="newlink"><small>"Convite criado. Envie este link:"</small><b>{move || link(&last.get())}</b>
                        <button class="btn alt sm" on:click=move |_| copy_text(&link(&last.get_untracked()))><I n="copy" class="sm" />"Copiar link"</button></div>
                </Show>
            </div>
        </Show>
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
#[component]
fn ImproveTab(c: Ctx) -> impl IntoView {
    let data = RwSignal::new(None::<ImprovementsList>);
    let body = RwSignal::new(String::new());
    let kind = RwSignal::new("melhoria".to_string());
    let reload = move || spawn_local(async move {
        match c.api().improvements().await { Ok(v) => data.set(Some(v)), Err(e) => c.fail(e) }
    });
    reload();
    let add = move |_| {
        let b = body.get_untracked().trim().to_string();
        if b.is_empty() { return }
        let req = ImprovementReq { body: b, kind: kind.get_untracked(), area: None };
        spawn_local(async move { match c.api().add_improvement(&req).await { Ok(_) => { body.set(String::new()); reload() } Err(e) => c.fail(e) } });
    };
    let open_items = move || data.get().map(|d| d.items.into_iter().filter(|i| i.batch.is_none()).collect::<Vec<_>>()).unwrap_or_default();
    let batches = move || {
        let mut out: Vec<(i32, Vec<Improvement>)> = vec![];
        for i in data.get().map(|d| d.items).unwrap_or_default().into_iter().filter(|i| i.batch.is_some()) {
            let b = i.batch.unwrap_or(0);
            match out.iter_mut().find(|x| x.0 == b) { Some(x) => x.1.push(i), None => out.push((b, vec![i])) }
        }
        out.sort_by_key(|x| -x.0);
        out
    };
    let kind_label = |k: &str| match k { "bug" => "Bug", "urgente" => "Urgente", _ => "Melhoria" };
    let row = move |i: Improvement, closed: bool| {
        let id = i.id;
        view! {
            <div class="li imp">
                <span class=format!("kind k-{}", i.kind)>{kind_label(&i.kind)}</span>
                <b><span class="body">{i.body.clone()}</span><small>{format!("{} · {}{}", i.author, date(i.created_at as f64), if i.files.is_empty() { String::new() } else { format!(" · {} print(s)", i.files.len()) })}</small></b>
                {if closed {
                    view! { <button class="ib" title="Reabrir" aria-label="Reabrir" on:click=move |_| spawn_local(async move { match c.api().reopen_improvement(id).await { Ok(_) => reload(), Err(e) => c.fail(e) } })><I n="reply" class="sm" /></button> }.into_any()
                } else {
                    view! { <button class="ib" title="Apagar" aria-label="Apagar" on:click=move |_| spawn_local(async move { match c.api().delete_improvement(id).await { Ok(_) => reload(), Err(e) => c.fail(e) } })><I n="trash" class="sm" /></button> }.into_any()
                }}
            </div>
        }
    };
    view! {
        <div class="card pad">
            <label class="field"><span>"Novo pedido"</span><textarea rows="3" placeholder="O que precisa mudar?" prop:value=move || body.get() on:input=move |e| body.set(event_target_value(&e))></textarea></label>
            <div class="seg">{["bug", "melhoria", "urgente"].into_iter().map(|k| view! {
                <button class:on=move || kind.get() == k on:click=move |_| kind.set(k.to_string())>{kind_label(k)}</button>
            }).collect_view()}</div>
            <button class="btn" on:click=add><I n="plus" class="sm" />"Anotar"</button>
        </div>
        <div class="label">{move || format!("LOTE {} (ABERTO) · {} PEDIDO(S)", data.get().map(|d| d.next_batch).unwrap_or(1), open_items().len())}</div>
        <div class="card">
            <Show when=move || open_items().is_empty()><div class="li mute">"Nenhum pedido aberto."</div></Show>
            {move || open_items().into_iter().map(|i| row(i, false)).collect_view()}
        </div>
        <Show when=move || !open_items().is_empty()>
            <Confirm label="Fechar o lote" on=Callback::new(move |_| spawn_local(async move { match c.api().close_improvements().await { Ok(r) => { c.fail(format!("Lote {} fechado com {} pedido(s).", r.batch, r.count)); reload() } Err(e) => c.fail(e) } })) />
        </Show>
        {move || batches().into_iter().map(|(b, items)| view! {
            <div class="label">{format!("LOTE {b} · {} PEDIDO(S)", items.len())}</div>
            <div class="card">{items.into_iter().map(|i| row(i, true)).collect_view()}</div>
        }).collect_view()}
    }
}

#[component]
fn Thumb(c: Ctx, source: String, id: Id) -> impl IntoView {
    let url = RwSignal::new(String::new());
    let (tok, base) = (c.tok(), c.base_url());
    spawn_local(async move {
        if let Ok(v) = blob_url4(&format!("{base}/admin/media/{source}/{id}"), &tok, 0).await { let _ = url.try_set(v.as_string().unwrap_or_default()); }
    });
    view! { <Show when=move || !url.get().is_empty() fallback=|| view! { <span class="ph"><I n="image" /></span> }><img src=move || url.get() alt="" loading="lazy" /></Show> }
}

/// Galeria e Lixeira: imagens ou arquivos, por tipo, 24 por página.
#[component]
fn MediaTab(c: Ctx, trash: bool) -> impl IntoView {
    let images = RwSignal::new(true);
    let kind = RwSignal::new(String::new());
    let page = RwSignal::new(0i32);
    let list = RwSignal::new(Vec::<MediaItem>::new());
    let pw = RwSignal::new(String::new());
    let empty_ask = RwSignal::new(false);
    let owner = move || c.user.get().is_some_and(|u| u.role == Role::Owner);
    let reload = move || spawn_local(async move {
        match c.api().media(trash, images.get_untracked(), page.get_untracked(), &kind.get_untracked()).await { Ok(v) => list.set(v), Err(e) => c.fail(e) }
    });
    reload();
    let act = move |f: std::pin::Pin<Box<dyn std::future::Future<Output = Result<serde_json::Value, String>>>>| spawn_local(async move { match f.await { Ok(_) => reload(), Err(e) => c.fail(e) } });
    view! {
        <div class="seg"><button class:on=move || images.get() on:click=move |_| { images.set(true); page.set(0); reload() }><I n="image" class="sm" />"Imagens"</button>
            <button class:on=move || !images.get() on:click=move |_| { images.set(false); page.set(0); reload() }><I n="file" class="sm" />"Arquivos"</button></div>
        <div class="fchips">{[("", "Todos"), ("chat", "Chat"), ("avatar", "Fotos de perfil"), ("banner", "Banners"), ("print", "Prints")].into_iter().map(|(k, l)| view! {
            <button class="chip" class:on=move || kind.get() == k on:click=move |_| { kind.set(k.to_string()); page.set(0); reload() }>{l}</button>
        }).collect_view()}</div>
        <Show when=move || list.get().is_empty()><p class="mute center pad">{if trash { "A Lixeira está vazia." } else { "Nada por aqui." }}</p></Show>
        <div class="mgrid" class:files=move || !images.get()>
            <For each=move || list.get() key=|m| (m.source.clone(), m.id) children=move |m| {
                let (src, id) = (m.source.clone(), m.id);
                let src2 = src.clone();
                let img = m.mime.starts_with("image/");
                view! {
                    <div class="mitem">
                        {if img { view! { <div class="thumb"><Thumb c=c source=src.clone() id=id /></div> }.into_any() } else { view! { <div class="thumb ph"><I n="file" /></div> }.into_any() }}
                        <div class="minfo"><b>{m.name.clone()}</b><small>{format!("@{} · {} · {}", m.owner, bytes(m.size), if m.at > 0 { date(m.at as f64) } else { "—".into() })}</small><small>{m.origin.clone()}</small></div>
                        <div class="macts">{if trash { view! {
                            <button class="btn alt sm" on:click=move |_| act(Box::pin(async move { c.api().media_restore(id).await }))><I n="reply" class="sm" />"Recuperar"</button>
                            <Show when=owner><Confirm label="Apagar de vez" danger=true on=Callback::new(move |_| act(Box::pin(async move { c.api().media_purge(id).await }))) /></Show>
                        }.into_any() } else { view! {
                            <Confirm label="Mandar para a Lixeira" on=Callback::new(move |_| { let s = src2.clone(); act(Box::pin(async move { c.api().media_trash(&s, id).await })) }) />
                        }.into_any() }}</div>
                    </div>
                }
            } />
        </div>
        <div class="pager">
            <button class="btn alt sm auto" disabled=move || page.get() == 0 on:click=move |_| { page.update(|p| *p -= 1); reload() }><I n="angle-left" class="sm" />"Anterior"</button>
            <span class="mute small">{move || format!("Página {}", page.get() + 1)}</span>
            <button class="btn alt sm auto" disabled=move || list.get().len() < 24 on:click=move |_| { page.update(|p| *p += 1); reload() }>"Próxima"<I n="angle-right" class="sm" /></button>
        </div>
        {(trash).then(|| view! {
            <Show when=owner>
                <div class="label">"ESVAZIAR A LIXEIRA"</div>
                <div class="card pad">
                    <p class="mute small">"Apaga tudo de vez. Não dá para desfazer."</p>
                    <button class="btn danger sm auto" on:click=move |_| { pw.set(String::new()); empty_ask.set(true) }>"Esvaziar a Lixeira"</button>
                </div>
                <Show when=move || empty_ask.get()>
                    <div class="mshade" on:click=move |_| empty_ask.set(false)>
                        <div class="modal confirm" on:click=|e| e.stop_propagation()>
                            <h3>"Esvaziar a Lixeira"</h3>
                            <p>"Apaga de vez tudo o que está na Lixeira. Não dá para desfazer. Digite a sua senha para confirmar."</p>
                            <div class="mbody"><label class="field"><span>"Sua senha"</span><input id="emptypw" type="password" placeholder="Digite a sua senha" autocomplete="current-password" prop:value=move || pw.get() on:input=move |e| pw.set(event_target_value(&e)) /></label></div>
                            <div class="ufoot">
                                <button class="btn alt" on:click=move |_| empty_ask.set(false)>"Cancelar"</button>
                                <button class="btn red" on:click=move |_| { let p = pw.get_untracked(); if p.is_empty() { return c.fail("Digite a sua senha.") } pw.set(String::new()); empty_ask.set(false); act(Box::pin(async move { c.api().empty_trash(&p).await })) }>"Confirmar"</button>
                            </div>
                        </div>
                    </div>
                </Show>
            </Show>
        })}
    }
}

/// Saúde do Sistema: versão, tempo ligado, backup, banco e rotinas.
#[component]
fn HealthTab(c: Ctx) -> impl IntoView {
    let h = RwSignal::new(None::<SystemHealth>);
    let notify = RwSignal::new(false);
    spawn_local(async move {
        match c.api().health().await { Ok(v) => { notify.set(v.notify_me); h.set(Some(v)) } Err(e) => c.fail(e) }
    });
    let up = |s: i64| { let d = s / 86400; let hh = s / 3600 % 24; let m = s / 60 % 60; if d > 0 { format!("{d}d {hh}h") } else { format!("{hh}h {m}min") } };
    view! {
        {move || h.get().map(|v| {
            let smtp = v.smtp;
            view! {
                <div class="stats">
                    <div class="stat"><I n="bolt" class="sm" /><b>{v.version.clone()}</b><small>"Versão do servidor"</small></div>
                    <div class="stat"><I n="signal" class="sm" /><b>{up(v.uptime_s)}</b><small>"Ligado há"</small></div>
                    <div class="stat"><I n="folder-cog" class="sm" /><b>{bytes(v.db_bytes)}</b><small>{format!("Banco · {} tabelas", v.db_tables)}</small></div>
                </div>
                <div class="label">"BACKUP"</div>
                <div class="card"><div class="li"><I n=if v.backup_ok { "check" } else { "mic-alert" } class=if v.backup_ok { "ok" } else { "red" } /><b>{v.backup.clone()}</b></div></div>
                <div class="label">"ROTINAS AUTOMÁTICAS"</div>
                <div class="card">{v.routines.iter().map(|r| view! {
                    <div class="li"><span class="hdot" class:on=r.ok></span><b>{r.name.clone()}<small>{format!("{} · {} · última vez: {}", r.desc, r.every, if r.last_ms > 0 { when(r.last_ms) } else { "ainda não rodou".into() })}</small>
                        {(!r.detail.is_empty()).then(|| view! { <small>{r.detail.clone()}</small> })}</b></div>
                }).collect_view()}</div>
                <div class="label">"MAIORES TABELAS"</div>
                <div class="card">{v.tables.iter().take(8).map(|t| view! {
                    <div class="li"><b>{t.name.clone()}<small>{format!("{} linhas", t.rows)}</small></b><span class="mute small">{bytes(t.bytes)}</span></div>
                }).collect_view()}</div>
                <div class="card"><div class="li"><b>"Receber avisos do sistema por e-mail"<small>{if smtp { "Quando uma rotina falhar ou o banco cair." } else { "O servidor ainda não está configurado para mandar e-mail." }}</small></b>
                    <Toggle on=notify after=Callback::new(move |_| { let on = notify.get_untracked(); spawn_local(async move { if let Err(e) = c.api().health_notify(on).await { notify.set(!on); c.fail(e) } }) }) /></div></div>
            }
        })}
    }
}
