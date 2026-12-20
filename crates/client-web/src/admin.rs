//! Administração > Servidor: abas Geral (nome e foto) e Canais.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;

use crate::state::*;
use crate::ui::*;

#[component]
pub fn AdminServer(c: Ctx) -> impl IntoView {
    let tab = RwSignal::new(0u8);
    view! {
        <div class="screen">
            <Top c=c title="Administração".to_string() back=Screen::Home />
            <div class="scroll">
                <div class="tabs">
                    <button class:on=move || tab.get() == 0 on:click=move |_| tab.set(0)>"Geral"</button>
                    <button class:on=move || tab.get() == 1 on:click=move |_| tab.set(1)>"Canais"</button>
                    <Show when=move || c.perm("manage_roles")><button class:on=move || tab.get() == 2 on:click=move |_| tab.set(2)>"Cargos"</button></Show>
                </div>
                {move || match tab.get() { 0 => view! { <General c=c /> }.into_any(), 1 => view! { <ChannelsTab c=c /> }.into_any(), _ => view! { <RolesTab c=c /> }.into_any() }}
            </div>
        </div>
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
        <div class="card" style="padding:18px;text-align:center">
            <div style="display:flex;justify-content:center;margin-bottom:8px"><GuildIcon c=c size=104 /></div>
            <p class="mute small" style="margin-bottom:12px">"PNG ou JPG · até 2 MB"</p>
            <Show when=move || c.perm("manage_server_icon") fallback=move || view! { <p class="mute small">"Você não tem permissão para trocar a foto."</p> }>
                <button class="btn" on:click=change>"Trocar foto"</button>
            </Show>
        </div>
        <Show when=move || c.perm("manage_server")>
            <label class="field"><span>"Nome do servidor"</span><input prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></label>
            <button class="btn" on:click=save>"Salvar"</button>
        </Show>
    }
}

#[component]
fn ChannelsTab(c: Ctx) -> impl IntoView {
    let new_name = RwSignal::new(String::new());
    let new_voice = RwSignal::new(false);
    let confirm = RwSignal::new(0 as Id);
    let dragging = RwSignal::new(0 as Id);
    // move o canal `id` para o lugar do canal `target` (mesma categoria, mesmo tipo)
    let reorder = move |id: Id, target: Id| {
        let all = c.channels.get_untracked();
        let Some(me) = all.iter().find(|x| x.id == id).cloned() else { return };
        let mut sibs: Vec<&Channel> = all.iter().filter(|x| x.category_id == me.category_id && !x.name.starts_with("dm-")).collect();
        sibs.sort_by_key(|x| (x.position, x.id));
        let Some(pos) = sibs.iter().position(|x| x.id == target) else { return };
        if id == target {
            return;
        }
        spawn_local(async move { if let Err(e) = c.api().move_channel(id, me.category_id, pos as i32).await { c.fail(e) } });
    };
    let section = move |cat: Option<Id>, title: String| {
        let list = move || c.channels.get().into_iter().filter(|x| x.category_id == cat && !x.name.starts_with("dm-")).collect::<Vec<_>>();
        view! {
            <div class="label">{title}</div>
            <div class="card">
                <For each=list key=|ch| (ch.id, ch.name.clone()) children=move |ch| {
                    let id = ch.id;
                    let val = RwSignal::new(ch.name.clone());
                    let kind = ch.kind;
                    // vizinho anterior/seguinte na mesma categoria
                    let neighbour = move |dir: i32| -> Option<Id> {
                        let list: Vec<Channel> = c.channels.get().into_iter().filter(|x| x.category_id == cat && !x.name.starts_with("dm-")).collect();
                        let i = list.iter().position(|x| x.id == id)? as i32 + dir;
                        list.get(usize::try_from(i).ok()?).map(|x| x.id)
                    };
                    view! {
                        <div class="ro" draggable="true"
                            on:dragstart=move |_| dragging.set(id)
                            on:dragover=move |e| e.prevent_default()
                            on:drop=move |e| { e.prevent_default(); let d = dragging.get_untracked(); if d != 0 { dragging.set(0); reorder(d, id) } }>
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
            {move || (!c.channels.get().iter().any(|x| x.category_id.is_none() && !x.name.starts_with("dm-"))).then(|| ()).map_or_else(|| section(None, "SEM CATEGORIA".to_string()).into_any(), |_| ().into_any())}
            {move || { let mut k = c.cats.get(); k.sort_by_key(|x| (x.position, x.id)); k.into_iter().map(|k| section(Some(k.id), k.name.to_uppercase())).collect_view() }}
            <div class="card" style="padding:12px">
                <label class="field"><span>"Novo canal"</span><input placeholder="nome-do-canal" prop:value=move || new_name.get() on:input=move |e| new_name.set(event_target_value(&e)) /></label>
                <div class="seg"><button class:on=move || !new_voice.get() on:click=move |_| new_voice.set(false)><I n="hash" class="sm" />"Texto"</button><button class:on=move || new_voice.get() on:click=move |_| new_voice.set(true)><I n="volume" class="sm" />"Voz"</button></div>
                <button class="btn" on:click=create><I n="plus" class="sm" />"Novo canal"</button>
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
            <Show when=move || { let o = open.get(); o > 0 }><button class="btn danger" style="margin-top:8px" on:click=del>{move || if confirm.get() { "Toque de novo para apagar" } else { "Apagar cargo" }}</button></Show>
            <button class="link" style="margin:14px auto;display:block" on:click=move |_| open.set(0)>"Voltar à lista"</button>
        }>
            <div class="card">
                <For each=move || { let mut r = c.roles.get(); r.sort_by_key(|x| (x.position, x.id)); r } key=|r| (r.id, r.name.clone(), r.color.clone(), r.members) children=move |r| {
                    let base = !r.base.is_empty();
                    let r2 = r.clone();
                    view! {
                        <button class="li" disabled=base on:click=move |_| edit(Some(r2.clone()))>
                            <span class="ic" style=format!("background:{}", r.color)></span>
                            <b>{r.name.clone()}<small>{format!("{} pessoa(s){}", r.members, if base { " · cargo do sistema" } else { "" })}</small></b>
                            {(!base).then(|| view! { <I n="angle-right" class="sm go" /> })}
                        </button>
                    }
                } />
            </div>
            <button class="btn" on:click=move |_| edit(None)>"+ Novo cargo"</button>
        </Show>
    }
}
