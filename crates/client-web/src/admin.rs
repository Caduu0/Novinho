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
            <Top c=c title="Servidor".to_string() sub="Configurações › Administração".to_string() back=Screen::Settings />
            <div class="scroll">
                <div class="tabs">
                    <button class:on=move || tab.get() == 0 on:click=move |_| tab.set(0)>"Geral"</button>
                    <button class:on=move || tab.get() == 1 on:click=move |_| tab.set(1)>"Canais"</button>
                </div>
                <Show when=move || tab.get() == 0 fallback=move || view! { <ChannelsTab c=c /> }><General c=c /></Show>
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
    let section = move |kind: ChannelKind, title: &'static str| {
        let list = move || c.channels.get().into_iter().filter(|x| x.kind == kind && !x.name.starts_with("dm-")).collect::<Vec<_>>();
        view! {
            <div class="label">{title}</div>
            <div class="card">
                <For each=list key=|ch| (ch.id, ch.name.clone()) children=move |ch| {
                    let id = ch.id;
                    let val = RwSignal::new(ch.name.clone());
                    view! {
                        <div class="ro">
                            <span>{if kind == ChannelKind::Text { "#" } else { "🔊" }}</span>
                            <input prop:value=move || val.get() on:input=move |e| val.set(event_target_value(&e))
                                on:change=move |_| { spawn_local(async move { if let Err(e) = c.api().rename_channel(id, val.get_untracked().trim()).await { c.fail(e) } }) } />
                            <button class="ib" on:click=move |_| {
                                if confirm.get_untracked() == id {
                                    confirm.set(0);
                                    spawn_local(async move { if let Err(e) = c.api().delete_channel(id).await { c.fail(e) } });
                                } else { confirm.set(id) }
                            } aria-label="Apagar">{move || if confirm.get() == id { "❓" } else { "🗑" }}</button>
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
            {section(ChannelKind::Text, "TEXTO")}
            {section(ChannelKind::Voice, "VOZ")}
            <div class="card" style="padding:12px">
                <label class="field"><span>"Novo canal"</span><input placeholder="nome-do-canal" prop:value=move || new_name.get() on:input=move |e| new_name.set(event_target_value(&e)) /></label>
                <div class="seg"><button class:on=move || !new_voice.get() on:click=move |_| new_voice.set(false)>"# Texto"</button><button class:on=move || new_voice.get() on:click=move |_| new_voice.set(true)>"🔊 Voz"</button></div>
                <button class="btn" on:click=create>"+ Novo canal"</button>
            </div>
        </Show>
    }
}
