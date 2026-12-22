//! Perfil, cartão do membro, configurações, aparência, segurança/dispositivos e lista de membros.
use leptos::prelude::*;
use leptos::task::spawn_local;
use novinho_proto::*;

use serde_json::json;
use wasm_bindgen::prelude::*;

use crate::look;
use crate::state::*;
use crate::ui::*;

pub fn my_roles(c: Ctx, id: Id) -> Vec<RoleDef> {
    let roles = c.roles.get();
    let mine: Vec<Id> = c.members.get().iter().find(|m| m.user.id == id).map(|m| m.roles.clone()).unwrap_or_default();
    let mut v: Vec<RoleDef> = mine.iter().filter_map(|r| roles.iter().find(|x| x.id == *r).cloned()).collect();
    v.sort_by_key(|r| (r.base == "member", r.position));
    v
}

fn pills(roles: Vec<RoleDef>) -> impl IntoView {
    roles
        .into_iter()
        .map(|r| {
            let col = if r.color.is_empty() { "var(--mute)".to_string() } else { r.color.clone() };
            view! { <span class="pil" style=format!("--c:{col}")>{r.name}</span> }
        })
        .collect_view()
}

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = NovinhoUI, js_name = blobUrl, catch)]
    async fn blob_url3(url: &str, token: &str, ver: u32) -> Result<JsValue, JsValue>;
}

async fn change_img(c: Ctx, what: &str) {
    let shape = if what == "banner" { crate::crop::Shape::Banner } else { crate::crop::Shape::Avatar };
    crate::crop::pick_crop(c, format!("{}/me/{what}", c.base_url()), shape, Callback::new(move |_| c.av_ver.update(|v| *v += 1))).await;
}

/// Capa do perfil: a imagem da pessoa ou o degradê padrão.
#[component]
pub fn Banner(c: Ctx, id: Id) -> impl IntoView {
    let url = RwSignal::new(String::new());
    Effect::new(move |_| {
        let ver = c.av_ver.get();
        let (tok, base) = (c.tok(), c.base_url());
        spawn_local(async move {
            if let Ok(v) = blob_url3(&format!("{base}/users/{id}/banner"), &tok, ver).await {
                let _ = url.try_set(v.as_string().unwrap_or_default());
            }
        });
    });
    view! { <div class="ban" style=move || if url.get().is_empty() {
        let own = c.colors.with(|v| v.iter().find(|x| x.user_id == id && !x.banner.is_empty()).map(|x| x.banner.clone()));
        own.map(|h| format!("background:{h}")).unwrap_or_else(|| { let t = crate::ui::color_of(c, id); format!("background:linear-gradient(120deg,color-mix(in srgb,{t} 80%,#fff),{t} 45%,color-mix(in srgb,{t} 35%,#5b21b6))") }) } else { format!("background-image:url({})", url.get()) }></div> }
}

fn joined(c: Ctx, id: Id) -> String {
    c.members.get().into_iter().find(|m| m.user.id == id).filter(|m| m.joined_at > 0).map(|m| format!("No Novinho desde {}", date(m.joined_at as f64))).unwrap_or_default()
}

/// Configurações > Meu perfil: capa, foto, nome, "Sobre mim", formato e moldura.
#[component]
pub fn EditProfile(c: Ctx) -> impl IntoView {
    let name = RwSignal::new(c.user.get_untracked().map(|u| u.display_name).unwrap_or_default());
    let bio = RwSignal::new(String::new());
    let bio_saved = RwSignal::new(String::new());
    let email = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    if let Some(u) = c.user.get_untracked() {
        spawn_local(async move {
            if let Ok(v) = c.api().bio(u.id).await {
                let b = v["bio"].as_str().unwrap_or_default().to_string();
                bio.set(b.clone());
                bio_saved.set(b);
            }
            if let Ok(e) = c.api().my_email().await { email.set(e.email.unwrap_or_default()) }
        });
    }
    let saved_name = move || c.user.get().map(|u| u.display_name).unwrap_or_default();
    track_dirty(c, move || name.get().trim() != saved_name().trim() || bio.get().trim() != bio_saved.get().trim());
    let undo = Callback::new(move |_| { name.set(saved_name()); bio.set(bio_saved.get_untracked()) });
    let save = Callback::new(move |_| {
        if busy.get_untracked() { return }
        let (n, b) = (name.get_untracked().trim().to_string(), bio.get_untracked().trim().to_string());
        if n.is_empty() { return c.fail("O nome não pode ficar vazio.".to_string()) }
        busy.set(true);
        spawn_local(async move {
            if n != c.user.get_untracked().map(|u| u.display_name).unwrap_or_default() {
                match c.api().update_me(&n).await { Ok(u) => { name.set(u.display_name.clone()); c.user.set(Some(u)) } Err(e) => { busy.set(false); return c.fail(e) } }
            }
            if b != bio_saved.get_untracked() {
                match c.api().put_bio(&b).await { Ok(_) => bio_saved.set(b), Err(e) => { busy.set(false); return c.fail(e) } }
            }
            busy.set(false);
            c.ok("Perfil salvo.");
            load_members(c).await;
        });
    });
    let pick = move |what: &'static str| spawn_local(async move { change_img(c, what).await });
    // formato e moldura (VIP), como no app de PC
    let mine = move || {
        let me = c.user.get().map(|u| u.username.to_lowercase()).unwrap_or_default();
        c.frames.get().into_iter().find(|f| f.username.to_lowercase() == me).map(|f| (f.frame, f.color, f.square)).unwrap_or((0, String::new(), false))
    };
    let set_frame = move |frame: i32, color: String, square: bool| spawn_local(async move {
        match c.api().set_frame(frame, if frame == 6 { &color } else { "" }, square).await {
            Ok(_) => { if let Ok(f) = c.api().avatar_frames().await { c.frames.set(f) } }
            Err(e) => c.fail(e),
        }
    });
    const SW: [&str; 6] = ["#5865f2", "#8b5cf6", "#06b6d4", "#10b981", "#f43f5e", "#f59e0b"];
    // cor da moldura fixa: o seletor de cor do Novinho grava direto ao escolher
    let cur_col = move || { let (f, col, _) = mine(); match f { 1 => "#f0b232".to_string(), 2 => "#22d3ee".into(), 3 => "#ff5c9d".into(), 4 => "#23a559".into(), 6 => col, _ => String::new() } };
    let fcol = RwSignal::new(SW[0].to_string());
    Effect::new(move |_| { let cc = cur_col(); if !cc.is_empty() && !fcol.get_untracked().eq_ignore_ascii_case(&cc) { fcol.set(cc) } });
    Effect::new(move |_| {
        let v = fcol.get();
        let (f, _, sq) = untrack(mine);
        let cc = untrack(cur_col);
        if f != 0 && f != 5 && valid_hex(&v) && !v.eq_ignore_ascii_case(&cc) { set_frame(6, v, sq) }
    });
    let Some(me) = c.user.get_untracked() else { return ().into_any() };
    let uid = me.id;
    let who = move || {
        let mut t = format!("@{}", c.user.get().map(|u| u.username).unwrap_or_default());
        let roles: Vec<String> = my_roles(c, uid).into_iter().map(|r| r.name).collect();
        if !roles.is_empty() { t.push_str(&format!(" · {}", roles.join(" · "))) }
        t
    };
    let ftype = Signal::derive(move || match mine().0 { 0 => 0usize, 5 => 2, _ => 1 });
    view! {
        <WinHead c=c title="Meu perfil" sub="Foto, capa, nome e Sobre mim" />
        <div class="wc">
            <div class="wper">
                <div>
                    <div class="bx">
                        <button type="button" class="pcap" on:click=move |_| pick("banner")><Banner c=c id=uid /><span><I n="image-add" />"Trocar capa"</span></button>
                        <button type="button" class="pav" on:click=move |_| pick("avatar") aria-label="Trocar foto" title="Trocar foto"><Av c=c id=uid name=me.display_name.clone() size=88 /><span class="cam"><I n="photo-camera" class="sm" /></span></button>
                        <label class="lb" for="pf-name">"Nome de exibição"</label>
                        <div class="in v"><input id="pf-name" maxlength="32" prop:value=move || name.get() on:input=move |e| name.set(event_target_value(&e)) /></div>
                        <p class="hint">{who}</p>
                        <p class="hint">{move || { let e = email.get(); if e.is_empty() { "Sem e-mail cadastrado (peça a um admin)".to_string() } else { e } }}</p>
                        <label class="lb" for="pf-bio">"Sobre mim"</label>
                        <textarea id="pf-bio" class="ta" rows="3" maxlength="190" placeholder="Conte algo sobre você" prop:value=move || bio.get() on:input=move |e| bio.set(event_target_value(&e))></textarea>
                        <div class="cnt">{move || format!("{} de 190", bio.get().chars().count())}</div>
                    </div>
                    <Bx c=c t="Formato e moldura da foto" d="Todos veem a sua foto assim." vip="vip_frame">
                        <div class="pc2">
                            <Seg opts=opts(["Círculo", "Quadrado"]) v=Signal::derive(move || mine().2 as usize) on=Callback::new(move |i| { let (f, col, _) = untrack(mine); set_frame(f, col, i == 1) }) />
                            <Seg opts=opts(["Nenhuma", "Cor fixa", "RGB"]) v=ftype on=Callback::new(move |i| {
                                let (_, col, sq) = untrack(mine);
                                match i { 0 => set_frame(0, col, sq), 1 => set_frame(6, if col.is_empty() { SW[0].to_string() } else { col }, sq), _ => set_frame(5, col, sq) }
                            }) />
                        </div>
                        <Show when=move || ftype.get() == 1><div class="mt1"><span class="lbx">"Cor da moldura"</span><ColorPick v=fcol /></div></Show>
                    </Bx>
                </div>
                <div class="pvw"><span class="lbx">"Como os outros veem"</span>
                    <div class="pcard"><Banner c=c id=uid /><Av c=c id=uid name=me.display_name.clone() size=76 />
                        <div class="in2"><h3>{move || crown_of(c, uid, "before").map(|k| view! { <I n=k class="xs crown" /> })}{move || name.get()}{move || crown_of(c, uid, "after").map(|k| view! { <I n=k class="xs crown" /> })}</h3>
                            <div class="at">"@"{me.username.clone()}</div>
                            <Show when=move || !bio.get().trim().is_empty()><div class="abt mt1">{move || bio.get()}</div></Show></div></div>
                </div>
            </div>
        </div>
        <SaveBar c=c on_undo=undo on_save=save />
    }.into_any()
}

/// Item do menu das Configurações.
#[component]
fn Item(c: Ctx, icon: &'static str, title: &'static str, to: Screen) -> impl IntoView {
    view! { <button type="button" class="wi" class:sel=move || c.screen.get() == to on:click=move |_| go(c, to)><IOn n=icon on=Signal::derive(move || c.screen.get() == to) />{title}<I n="angle-right" class="sm go" /></button> }
}

fn go(c: Ctx, to: Screen) {
    if c.screen.get_untracked() != to { guard(c, move || c.screen.set(to)) }
}

/// Configurações: no celular, o menu e depois cada tela; no PC, uma janela com o menu à esquerda.
#[component]
pub fn SettingsWin(c: Ctx) -> impl IntoView {
    view! {
        <div class="win" class:idx=move || c.screen.get() == Screen::Settings on:click=move |_| close_win(c)>
            <nav class="wnav" on:click=|e| e.stop_propagation()>
                <h1><span>"Configurações"</span><button type="button" class="ib" on:click=move |_| close_win(c) aria-label="Fechar"><I n="close" /></button></h1>
                {move || c.user.get().map(|u| view! {
                    // no PC a janela abre em Meu perfil
                    <button type="button" class="me1" class:sel=move || matches!(c.screen.get(), Screen::EditProfile | Screen::Settings) on:click=move |_| go(c, Screen::EditProfile)>
                        <Av c=c id=u.id name=u.display_name.clone() size=44 status=true />
                        <span class="f1"><b>{u.display_name.clone()}</b><small>"Ver meu perfil"</small></span><I n="pencil" class="sm" />
                    </button>
                })}
                <div class="wg">"Conta"</div>
                <div class="wn"><Item c=c icon="shield" title="Segurança" to=Screen::Security /><Item c=c icon="laptop" title="Dispositivos conectados" to=Screen::Devices /></div>
                <div class="wg">"App"</div>
                <div class="wn"><Item c=c icon="mic" title="Voz e vídeo" to=Screen::Voice /><Item c=c icon="palette" title="Aparência" to=Screen::Appearance /><Item c=c icon="bell" title="Notificações" to=Screen::Notifications /></div>
                <Show when=move || crate::admin::any_tab(c)>
                    <div class="wg">"Servidor"</div>
                    <div class="wn"><Item c=c icon="crown" title="Administração" to=Screen::AdminServer /></div>
                </Show>
                <button type="button" class="wout" on:click=move |_| guard(c, move || logout(c))><I n="logout" />"Sair da conta"</button>
            </nav>
            <section class="wbody" on:click=|e| e.stop_propagation()>
                {move || match c.screen.get() {
                    Screen::Appearance => view! { <Appearance c=c /> }.into_any(),
                    Screen::Notifications => view! { <Notifications c=c /> }.into_any(),
                    Screen::Voice => view! { <VoiceSettings c=c /> }.into_any(),
                    Screen::Devices => view! { <Devices c=c /> }.into_any(),
                    Screen::Security => view! { <Security c=c /> }.into_any(),
                    Screen::AdminServer => view! { <crate::admin::AdminServer c=c /> }.into_any(),
                    // no celular esta parte fica escondida no menu: nada a carregar
                    Screen::Settings if !wide() => ().into_any(),
                    _ => view! { <EditProfile c=c /> }.into_any(),
                }}
            </section>
        </div>
    }
}

/// Aparência da conta, com as mesmas regras VIP do app de PC.
#[component]
pub fn Appearance(c: Ctx) -> impl IntoView {
    const THEMES: [(&str, &str, &str); 6] = [
        ("Escuro", "#0e0f13", "#2a2d36"),
        ("Claro", "#f4f5f7", "#c9ccd3"),
        ("Automático", "linear-gradient(90deg,#0e0f13 50%,#f4f5f7 50%)", "#80848e"),
        ("Meia-noite", "#0b1026", "#2a3978"),
        ("Floresta", "#0b1a12", "#1f5a3a"),
        ("Rosa", "#220c18", "#7a2850"),
    ];
    let cur = move || { let l = c.look.get(); if l.preset > 0 { l.preset as usize + 2 } else { l.theme as usize } };
    // os seletores de cor seguem a aparência da conta; escolher grava na hora
    let color = move |key: &'static str, get: fn(&look::Look) -> String| {
        let s = RwSignal::new(get(&c.look.get_untracked()));
        Effect::new(move |_| { let v = get(&c.look.get()); if s.get_untracked() != v { s.set(v) } });
        Effect::new(move |_| { let v = s.get(); if v != get(&c.look.get_untracked()) { look::set(c, &[(key, json!(v))]) } });
        s
    };
    let a1 = color("accent", |l| l.accent.clone());
    let a2 = color("accent2", |l| l.accent2.clone());
    let num = move |key: &'static str| Callback::new(move |i: usize| look::set(c, &[(key, json!(i))]));
    view! {
        <WinHead c=c title="Aparência" sub="Como o Novinho fica na sua tela" />
        <div class="wc">
            <Bx c=c t="Tema" d="Escuro, claro ou o mesmo do aparelho são grátis. Os outros são VIP.">
                <div class="ths">
                    {THEMES.into_iter().enumerate().map(|(i, (n, b, p))| { let shut = move || i > 2 && !c.perm("vip_themes"); view! {
                        <button type="button" class="th" class:on=move || cur() == i style=format!("--b:{b};--p:{p}") disabled=shut on:click=move |_| look::set_theme(c, i)>
                            <i>{(i > 2).then(|| view! { <span class="vip">"VIP"</span> })}</i>{n}</button>
                    } }).collect_view()}
                </div>
            </Bx>
            <div class="pc2">
                <Bx c=c t="Cor principal" d="Botões, destaques e o menu." vip="vip_colors"><ColorPick v=a1 /></Bx>
                <Bx c=c t="Cor secundária" d="A outra ponta do degradê dos botões." vip="vip_colors">
                    <ColorPick v=a2><button type="button" class="sbt" class:cus=move || a2.get().is_empty() on:click=move |_| a2.set(String::new())>"Automática"</button></ColorPick></Bx>
                <Bx c=c t="Mensagens" d="Em lista ou em balões." vip="vip_layout">
                    <Seg opts=opts(["Lista", "Balões"]) v=Signal::derive(move || c.look.get().bubbles as usize) on=Callback::new(move |i| look::set(c, &[("bubbles", json!(i == 1))])) /></Bx>
                <Bx c=c t="Hora" d="Como a hora aparece nas mensagens.">
                    <Seg opts=opts(["24 horas", "12 horas"]) v=Signal::derive(move || c.look.get().hour12 as usize) on=Callback::new(move |i| look::set(c, &[("hour12", json!(i == 1))])) /></Bx>
                <Bx c=c t="Densidade" d="Espaço entre canais, membros e mensagens." vip="vip_layout">
                    <Seg opts=opts(["Compacta", "Normal", "Confortável"]) v=Signal::derive(move || c.look.get().density as usize) on=num("density") /></Bx>
                <Bx c=c t="Cantos" d="Formato de botões e caixas." vip="vip_corners">
                    <Seg opts=opts(["Retos", "Normais", "Redondos"]) v=Signal::derive(move || c.look.get().corners as usize) on=num("corners") /></Bx>
                <Bx c=c t="Tamanho da fonte" d="Só o texto." vip="vip_layout">
                    <Seg opts=opts(["Pequena", "Normal", "Grande", "Maior"]) v=Signal::derive(move || { let f = c.look.get().font; if f < 0.95 { 0 } else if f < 1.05 { 1 } else if f < 1.2 { 2 } else { 3 } })
                        on=Callback::new(move |i: usize| look::set(c, &[("font", json!(look::FONTS[i.min(3)]))])) /></Bx>
            </div>
        </div>
    }
}

/// Segurança: verificação em duas etapas e chaves de acesso.
#[component]
pub fn Security(c: Ctx) -> impl IntoView {
    let keys = RwSignal::new(Vec::<PasskeyInfo>::new());
    let kerr = RwSignal::new(String::new());
    let reload = move || spawn_local(async move { if let Ok(k) = c.api().passkeys().await { let _ = keys.try_set(k); } });
    reload();
    let on2fa = move || c.me.get().is_some_and(|m| m.two_factor_enabled);
    let refresh = move || async move { if let Ok(m) = c.api().me().await { c.me.set(Some(m)) } };
    // 0 nada, 1 ativando, 2 desativando, 3 mostrando os códigos de recuperação
    let step = RwSignal::new(0u8);
    let setup = RwSignal::new(None::<MfaSetupResp>);
    let (code, pass) = (RwSignal::new(String::new()), RwSignal::new(String::new()));
    let recs = RwSignal::new(Vec::<String>::new());
    let err = RwSignal::new(String::new());
    let busy = RwSignal::new(false);
    let open = move |s: u8| { code.set(String::new()); pass.set(String::new()); err.set(String::new()); step.set(s) };
    let start = move |_| {
        if busy.get_untracked() { return }
        busy.set(true);
        spawn_local(async move {
            match c.api().two_factor_setup().await { Ok(s) => { setup.set(Some(s)); open(1) } Err(e) => c.fail(e) }
            busy.set(false);
        });
    };
    let confirm = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        if busy.get_untracked() { return }
        busy.set(true);
        err.set(String::new());
        spawn_local(async move {
            match c.api().two_factor_confirm(code.get_untracked().trim()).await {
                Ok(r) => { recs.set(r.recovery_codes); setup.set(None); step.set(3); refresh().await }
                Err(e) => err.set(e),
            }
            busy.set(false);
        });
    };
    let disable = move |e: leptos::ev::SubmitEvent| {
        e.prevent_default();
        if busy.get_untracked() { return }
        busy.set(true);
        err.set(String::new());
        spawn_local(async move {
            match c.api().two_factor_disable(&pass.get_untracked(), code.get_untracked().trim()).await {
                Ok(_) => { step.set(0); c.ok("Verificação em duas etapas desativada."); refresh().await }
                Err(e) => err.set(e),
            }
            busy.set(false);
        });
    };
    let show_err = move || (!err.get().is_empty()).then(|| view! { <p class="msg-err">{err.get()}</p> });
    view! {
        <WinHead c=c title="Segurança" sub="Proteção da sua conta" />
        <div class="wc">
            <div class="bx">
                <h4><span class:green=on2fa class:mute=move || !on2fa() style="display:flex"><I n="shield" class="sm" /></span>"Verificação em duas etapas"
                    <span class="stt mla" style=move || if on2fa() { "" } else { "--sc:var(--mute)" }>{move || if on2fa() { "Ativada" } else { "Desativada" }}</span></h4>
                <p class="d">"Além da senha, o login pede um código de 6 dígitos do aplicativo no seu celular."</p>
                <div class="c">
                    {move || match step.get() {
                        1 => view! {
                            <p class="hb">"Abra o link no celular, ou digite a chave no app autenticador, e depois escreva aqui o código de 6 dígitos."</p>
                            {setup.get().map(|s| view! { <div class="mt1"><crate::auth::SetupKey s=s /></div> })}
                            <form on:submit=confirm><span class="lb">"Código de 6 dígitos"</span><crate::auth::CodeBox v=code />{show_err}
                                <div class="row"><button type="submit" class="sbt y">"Ativar"</button><button type="button" class="sbt" on:click=move |_| open(0)>"Cancelar"</button></div></form>
                        }.into_any(),
                        2 => view! {
                            <form on:submit=disable>
                                <span class="lbx">"Sua senha"</span><div class="in v"><input type="password" autocomplete="current-password" prop:value=move || pass.get() on:input=move |e| pass.set(event_target_value(&e)) /></div>
                                <span class="lb">"Código do app (ou um código de recuperação)"</span><div class="in v"><input autocomplete="one-time-code" prop:value=move || code.get() on:input=move |e| code.set(event_target_value(&e)) /></div>{show_err}
                                <div class="row mt1"><button type="submit" class="sbt r">"Desativar"</button><button type="button" class="sbt" on:click=move |_| open(0)>"Cancelar"</button></div></form>
                        }.into_any(),
                        3 => view! {
                            <p class="hb">"Guarde estes códigos em lugar seguro. Se perder o app autenticador, eles são o único jeito de entrar. Aparecem só esta vez."</p>
                            <pre class="recs">{recs.get().join("\n")}</pre>
                            <div class="row"><button type="button" class="sbt" on:click=move |_| copy_text(&recs.get_untracked().join("\n"))><I n="copy" class="xs" />"Copiar códigos"</button>
                                <button type="button" class="sbt y" on:click=move |_| { recs.set(vec![]); open(0) }>"Anotei"</button></div>
                        }.into_any(),
                        _ => if on2fa() { view! { <button type="button" class="sbt r" on:click=move |_| open(2)>"Desativar"</button> }.into_any() }
                            else { view! { <button type="button" class="sbt y" on:click=start>"Ativar"</button> }.into_any() },
                    }}
                </div>
            </div>
            <div class="bx">
                <h4><I n="key" class="sm" />"Chaves de acesso"</h4>
                <p class="d">"Entre com digital, Face ID ou PIN, sem digitar código."</p>
                <div class="c">
                    <For each=move || keys.get() key=|k| k.id children=move |k| {
                        let id = k.id;
                        view! { <div class="tr"><span>{k.name.clone()}<small>{format!("Adicionada em {}", date(k.created_at as f64))}</small></span>
                            <button type="button" class="sbt r" on:click=move |_| spawn_local(async move { if let Err(e) = c.api().passkey_remove(id).await { c.fail(e) } reload() })><I n="trash" class="xs" />"Remover"</button></div> }
                    } />
                    <Show when=move || !kerr.get().is_empty()><p class="msg-err">{move || kerr.get()}</p></Show>
                    <button type="button" class="sbt s6" on:click=move |_| {
                        kerr.set(String::new());
                        spawn_local(async move { match crate::auth::passkey_register(c).await { Ok(()) => reload(), Err(e) => kerr.set(e) } });
                    }><I n="plus" class="xs" />"Adicionar chave neste aparelho"</button>
                </div>
            </div>
        </div>
    }
}

/// Onde a conta está aberta agora.
#[component]
pub fn Devices(c: Ctx) -> impl IntoView {
    let sessions = RwSignal::new(Vec::<SessionInfo>::new());
    let reload = move || spawn_local(async move { match c.api().sessions().await { Ok(s) => { let _ = sessions.try_set(s); } Err(e) => c.fail(e) } });
    reload();
    let seen = move |t: i64| {
        let d = day_name(t as f64);
        let d = if d == "Hoje" || d == "Ontem" { d.to_lowercase() } else { format!("em {d}") };
        format!("Visto {d} às {}", hm(t as f64, !c.look.get_untracked().hour12))
    };
    view! {
        <WinHead c=c title="Dispositivos conectados" sub="Onde a sua conta está aberta" />
        <div class="wc">
            <div class="tb dv">
                <For each=move || sessions.get() key=|s| (s.id, s.current) children=move |s| {
                    let id = s.id;
                    let label = if s.device.is_empty() { "Dispositivo".to_string() } else { s.device.clone() };
                    let l = label.to_lowercase();
                    let phone = ["celular", "iphone", "android"].iter().any(|x| l.contains(x));
                    let sub = if s.current { "Visto agora".to_string() } else { seen(s.last_seen.unwrap_or(s.created_at)) };
                    view! {
                        <div class="rw1"><span class="ic"><I n=if phone { "mobile" } else { "laptop" } class="sm" /></span>
                            <span class="who"><b>{label}</b><small>{sub}</small></span>
                            {if s.current { view! { <span class="stt">"Este aparelho"</span> }.into_any() } else { view! {
                                <button type="button" class="sbt r pl" on:click=move |_| spawn_local(async move { if let Err(e) = c.api().end_session(id).await { c.fail(e) } reload() })>"Desconectar"</button>
                            }.into_any() }}</div>
                    }
                } />
            </div>
            <Show when=move || sessions.with(|s| s.len() > 1)>
                <button type="button" class="sbt r" on:click=move |_| spawn_local(async move { if let Err(e) = c.api().end_others().await { c.fail(e) } reload() })><I n="logout" class="xs" />"Desconectar todos os outros"</button>
            </Show>
        </div>
    }
}

/// Cartão de uma pessoa (ou o meu, pela barra de baixo). Tocar fora fecha.
#[component]
pub fn MemberCard(c: Ctx, id: Id) -> impl IntoView {
    let bio = RwSignal::new(String::new());
    spawn_local(async move {
        if let Ok(v) = c.api().bio(id).await {
            let _ = bio.try_set(v["bio"].as_str().unwrap_or_default().to_string());
        }
    });
    let info = move || c.members.get().into_iter().find(|m| m.user.id == id);
    let user = Memo::new(move |_| info().map(|m| m.user).or_else(|| c.cur_dm.get().filter(|u| u.id == id)).or_else(|| c.vstates.get().into_iter().find(|s| s.user.id == id).map(|s| s.user)).or_else(|| c.user.get().filter(|u| u.id == id)).map(|u| (u.id, u.display_name, u.username)));
    let can_dm = move || c.user.get().is_some_and(|me| me.id != id) && c.people.get().iter().any(|p| p.user.id == id);
    let plat = move || info().and_then(|m| plat_icon(&m.platform, "xs"));
    let on = move || c.online.get().contains(&id);
    let dm = move |_| {
        let u = info().map(|m| m.user).or_else(|| c.people.get_untracked().into_iter().find(|p| p.user.id == id).map(|p| p.user));
        if let Some(u) = u { open_dm_with(c, u) }
    };
    view! {
        <div class="shade cc" on:click=move |_| c.card.set(None)>
            <div class="ccw" on:click=move |e| e.stop_propagation()>
                <div class="pcard">
                    <Banner c=c id=id />
                    <button type="button" class="ib x" on:click=move |_| c.card.set(None) aria-label="Fechar"><I n="close" class="sm" /></button>
                    {move || user.get().map(|(uid, name, uname)| view! {
                        <Av c=c id=uid name=name.clone() size=92 />
                        <div class="in2">
                            <h3><CName c=c id=uid name=name /></h3>
                            <div class="at">"@"{uname}{plat}</div>
                            <div class="s9"><span class="pil" class:g=on style=move || if on() { "--c:var(--green)" } else { "" }>{move || if on() { "Disponível" } else { "Offline" }}</span></div>
                            <div class="pils">{move || pills(my_roles(c, id))}</div>
                            <Show when=move || !bio.get().trim().is_empty()><div class="abt"><small>"Sobre mim"</small>{move || bio.get()}</div></Show>
                            {move || Some(joined(c, id)).filter(|j| !j.is_empty()).map(|j| view! { <div class="since"><I n="star" class="xs" />{j}</div> })}
                            <Show when=can_dm><button type="button" class="btn" on:click=dm><I n="message" class="sm" />"Enviar mensagem"</button></Show>
                        </div>
                    })}
                </div>
            </div>
        </div>
    }
}

fn pref_toggle(k: &'static str, def: bool) -> RwSignal<bool> {
    let on = RwSignal::new(pref(k, if def { "1" } else { "0" }) == "1");
    Effect::new(move |_| set_pref(k, if on.get() { "1" } else { "0" }));
    on
}

#[component]
pub fn Notifications(c: Ctx) -> impl IntoView {
    let state = RwSignal::new(notify_state());
    let popup = pref_toggle("n_popup", true);
    let sound = pref_toggle("n_sound", true);
    let preview = pref_toggle("n_preview", true);
    let only_mentions = pref_toggle("n_mentions", false);
    let me = c.user.get_untracked().map(|u| u.username).unwrap_or_default();
    view! {
        <WinHead c=c title="Notificações" sub="Do que e como avisar" />
        <div class="wc">
            <div class="bx t"><div class="tr"><span>"Permissão do navegador"<small>{move || match state.get().as_str() { "denied" => "Bloqueada: libere nas configurações do site, no navegador.", "unsupported" => "Este navegador não mostra avisos.", _ => "Sem ela o aviso não aparece na tela." }}</small></span>
                {move || match state.get().as_str() {
                    "granted" => view! { <span class="stt">"Permitido"</span> }.into_any(),
                    "default" => view! { <button type="button" class="sbt y" on:click=move |_| spawn_local(async move { ask_notify().await; state.set(notify_state()) })>"Permitir"</button> }.into_any(),
                    _ => view! { <span class="stt" style="--sc:var(--red)">"Bloqueado"</span> }.into_any(),
                }}</div></div>
            <div class="bx t">
                <SwRow t="Mostrar aviso na tela" on=popup />
                <SwRow t="Mostrar prévia do texto" d="Desligado, o aviso diz só quem escreveu e onde." on=preview />
                <SwRow t="Tocar som" on=sound />
                <SwRow t="Só quando me mencionarem" d=format!("Alguém escreve @{me}, @Todos ou um cargo seu.") on=only_mentions />
            </div>
            <p class="hb">"Os avisos funcionam enquanto o Novinho estiver aberto numa aba."</p>
        </div>
    }
}

/// Voz e vídeo: aparelhos, volume, teste do microfone e prévia da câmera.
#[component]
pub fn VoiceSettings(c: Ctx) -> impl IntoView {
    let list = RwSignal::new(Vec::<(String, String, String)>::new());
    let mic = RwSignal::new(pref("mic", ""));
    let out = RwSignal::new(pref("out", ""));
    let cam = RwSignal::new(pref("cam", ""));
    let vol = RwSignal::new(pref("outvol", "100").parse::<f64>().unwrap_or(100.0));
    let echo = pref_toggle("echo", true);
    let noise = pref_toggle("noise", true);
    let agc = pref_toggle("agc", true);
    let testing = RwSignal::new(false);
    let level = RwSignal::new(0.0f64);
    let preview = RwSignal::new(false);
    spawn_local(async move {
        let s = devices().await.as_string().unwrap_or_default();
        let v: Vec<serde_json::Value> = serde_json::from_str(&s).unwrap_or_default();
        list.set(v.iter().map(|d| (d["k"].as_str().unwrap_or("").to_string(), d["id"].as_str().unwrap_or("").to_string(), d["l"].as_str().unwrap_or("").to_string())).collect());
    });
    // ao sair da tela, desliga o teste e a prévia
    on_cleanup(move || {
        spawn_local(async move {
            let _ = mic_test(false).await;
            let _ = cam_preview("campv", false).await;
        });
    });
    let run_test = move |_| {
        let on = !testing.get_untracked();
        spawn_local(async move {
            let ok = mic_test(on).await.as_bool().unwrap_or(false);
            if on && !ok {
                return c.fail("Não consegui abrir o microfone. Libere o acesso no navegador.");
            }
            testing.set(on);
            while on && testing.try_get_untracked() == Some(true) {
                level.set(mic_level());
                gloo_timers::future::TimeoutFuture::new(80).await;
            }
            let _ = level.try_set(0.0);
        });
    };
    let run_preview = move |_| {
        let on = !preview.get_untracked();
        spawn_local(async move {
            let ok = cam_preview("campv", on).await.as_bool().unwrap_or(false);
            if on && !ok {
                return c.fail("Não consegui abrir a câmera. Libere o acesso no navegador.");
            }
            preview.set(on);
        });
    };
    let select = move |kind: &'static str, key: &'static str, sig: RwSignal<String>, live: &'static str| {
        let opts = Signal::derive(move || {
            let mut v = vec![(String::new(), "Padrão do aparelho".to_string())];
            v.extend(list.get().into_iter().filter(|d| d.0 == kind).map(|d| (d.1, d.2)));
            v
        });
        let pick = Callback::new(move |v: String| {
            set_pref(key, &v);
            if !live.is_empty() { let v = v.clone(); spawn_local(async move { switch_device(live, &v).await }) }
            if kind == "audioinput" && testing.get_untracked() { spawn_local(async move { let _ = mic_test(true).await; }) }
            if kind == "videoinput" && preview.get_untracked() { spawn_local(async move { let _ = cam_preview("campv", true).await; }) }
        });
        view! { <Dropdown v=sig opts=opts on_pick=pick /> }
    };
    let has_out = move || list.get().iter().any(|d| d.0 == "audiooutput");
    view! {
        <WinHead c=c title="Voz e vídeo" sub="Microfone, fone e câmera" />
        <div class="wc">
            <div class="pc2">
                <Bx c=c t="Microfone">
                    {select("audioinput", "mic", mic, "audioinput")}
                    <div class="row mt"><button type="button" class="sbt" on:click=run_test><I n="mic" class="xs" />{move || if testing.get() { "Parar teste" } else { "Testar microfone" }}</button>
                        <span class="lvl" style=move || format!("--w:{:.0}%;--fc:var(--green)", level.get() * 100.0)></span></div>
                </Bx>
                <Bx c=c t="Fone / saída de som">
                    <Show when=has_out fallback=|| view! { <p class="hb">"Este navegador não deixa escolher a saída de som; usa a do aparelho."</p> }>
                        {select("audiooutput", "out", out, "audiooutput")}
                    </Show>
                    <div class="row volrow"><I n="volume" class="sm mute" />
                        <input type="range" min="0" max="100" step="1" aria-label="Volume" style=move || format!("--w:{:.0}%", vol.get()) prop:value=move || vol.get().to_string()
                            on:input=move |e| { let v: f64 = event_target_value(&e).parse().unwrap_or(100.0); vol.set(v); set_pref("outvol", &v.to_string()); set_volume(v / 100.0) } />
                        <span>{move || format!("{:.0}%", vol.get())}</span></div>
                </Bx>
            </div>
            <div class="bx t"><SwRow t="Cancelamento de eco" on=echo /><SwRow t="Redução de ruído" on=noise /><SwRow t="Volume automático do microfone" on=agc /></div>
            <Bx c=c t="Câmera">
                {select("videoinput", "cam", cam, "videoinput")}
                <div id="campv" class="campv" class:on=move || preview.get()></div>
                <button type="button" class="sbt mt" on:click=run_preview><I n="camera" class="xs" />{move || if preview.get() { "Desligar prévia" } else { "Ver prévia da câmera" }}</button>
            </Bx>
            <p class="hb">"Os aparelhos escolhidos valem na hora, até no meio de uma call. Eco, ruído e volume automático valem na próxima vez que o microfone ligar."</p>
        </div>
    }
}

fn valid_hex(t: &str) -> bool { t.len() == 7 && t.starts_with('#') && t[1..].chars().all(|ch| ch.is_ascii_hexdigit()) }
