//! Abas Galeria e Lixeira do painel admin.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    thread,
};

use novinho_client_core::Api;
use novinho_proto::{Id, MediaItem};
use slint::ComponentHandle;

use super::*;
use crate::admin_ui::dmhm;
use crate::attach::{open_viewer, save_as, size_text, thumbnail, Pixels};

const PAGE: usize = 24;

#[derive(Default)]
struct Shown {
    trash: bool,
    /// Subaba: imagens (senão, arquivos).
    images: bool,
    pages: i32,
    items: Vec<MediaItem>,
    more: bool,
}

static SHOWN: OnceLock<Mutex<Shown>> = OnceLock::new();
/// Miniaturas já baixadas. A chave muda quando a imagem muda (foto nova no mesmo perfil).
static THUMBS: OnceLock<Mutex<HashMap<String, Option<Pixels>>>> = OnceLock::new();
static LOADING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
/// Só a carga mais nova vale (trocar de aba depressa não mistura as listas).
static LOAD: AtomicU64 = AtomicU64::new(0);

fn shown() -> &'static Mutex<Shown> {
    SHOWN.get_or_init(|| Mutex::new(Shown { images: true, pages: 1, ..Default::default() }))
}
fn thumbs() -> &'static Mutex<HashMap<String, Option<Pixels>>> {
    THUMBS.get_or_init(Default::default)
}

fn key(m: &MediaItem) -> String {
    format!("{}:{}", m.source, m.id)
}
fn thumb_key(m: &MediaItem) -> String {
    format!("{}:{}:{}", key(m), m.at, m.size)
}

fn kind_label(kind: &str) -> &'static str {
    match kind {
        "avatar" => "Foto de perfil",
        "banner" => "Banner",
        "print" => "Print de melhoria",
        _ => "Chat",
    }
}

fn row(m: &MediaItem, trash: bool) -> MediaRow {
    let origin = if m.kind == "chat" { m.origin.clone() } else { kind_label(&m.kind).to_string() };
    let owner = if m.owner.is_empty() { "?".to_string() } else { format!("@{}", m.owner) };
    let when = if m.at > 0 { format!("{}{}", if trash { "na Lixeira desde " } else { "" }, dmhm(m.at)) } else { String::new() };
    let mut item = MediaRow {
        key: key(m).into(),
        name: m.name.as_str().into(),
        line1: format!("{owner} · {origin}").into(),
        line2: [size_text(m.size), when].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ").into(),
        ..Default::default()
    };
    if let Some(Some(p)) = thumbs().lock().unwrap().get(&thumb_key(m)) {
        item.thumb = slint::Image::from_rgba8(p.clone());
        item.has_thumb = true;
    }
    item
}

impl Ctx {
    fn push_media(&self) {
        let _ = self.ui.upgrade_in_event_loop(|w| {
            let (items, trash, images, more) = {
                let s = shown().lock().unwrap();
                (s.items.clone(), s.trash, s.images, s.more)
            };
            let g = w.global::<Gallery>();
            g.set_items(model(items.iter().map(|m| row(m, trash)).collect()));
            g.set_images(images);
            g.set_more(more);
        });
    }

    /// Carrega (ou recarrega, mantendo quantas páginas estavam abertas) a aba Galeria ou Lixeira.
    pub fn load_media(&self, api: &Api, trash: bool) -> Result<(), String> {
        let load = LOAD.fetch_add(1, Ordering::SeqCst) + 1;
        let (images, pages) = {
            let mut s = shown().lock().unwrap();
            if s.trash != trash {
                *s = Shown { trash, images: s.images, pages: 1, ..Default::default() };
            }
            (s.images, s.pages.max(1))
        };
        self.push_media();
        let mut items = Vec::new();
        let mut more = false;
        for page in 0..pages {
            let batch = api.media_list(trash, images, page)?;
            more = batch.len() == PAGE;
            items.extend(batch);
            if !more {
                break;
            }
        }
        if LOAD.load(Ordering::SeqCst) != load {
            return Ok(());
        }
        {
            let mut s = shown().lock().unwrap();
            s.items = items;
            s.more = more;
        }
        self.push_media();
        if images {
            self.load_thumbs(api.clone(), load);
        }
        Ok(())
    }

    fn load_thumbs(&self, api: Api, load: u64) {
        let todo: Vec<MediaItem> = {
            let items = shown().lock().unwrap().items.clone();
            let cache = thumbs().lock().unwrap();
            let mut loading = LOADING.get_or_init(Default::default).lock().unwrap();
            items.into_iter().filter(|m| !cache.contains_key(&thumb_key(m)) && loading.insert(thumb_key(m))).collect()
        };
        if todo.is_empty() {
            return;
        }
        let c = self.clone();
        thread::spawn(move || {
            let done = |k: &str| LOADING.get_or_init(Default::default).lock().unwrap().remove(k);
            for (i, m) in todo.iter().enumerate() {
                // trocou de aba: para de baixar
                if LOAD.load(Ordering::SeqCst) != load {
                    todo[i..].iter().for_each(|m| {
                        done(&thumb_key(m));
                    });
                    return;
                }
                if let Ok(bytes) = api.media_bytes(&m.source, m.id) {
                    let mut cache = thumbs().lock().unwrap();
                    if cache.len() > 300 {
                        cache.clear();
                    }
                    cache.insert(thumb_key(m), thumbnail(&bytes, 240, 180));
                    drop(cache);
                    c.push_media();
                }
                done(&thumb_key(m));
            }
        });
    }
}

fn find(k: &str) -> Option<MediaItem> {
    shown().lock().unwrap().items.iter().find(|m| key(m) == k).cloned()
}

/// Faz a ação no servidor e recarrega a lista.
fn act(c: &Ctx, ok: &'static str, run: impl FnOnce(&Api) -> Result<(), String> + Send + 'static) {
    c.admin_task(move |c, api| match run(&api) {
        Ok(()) => {
            let trash = shown().lock().unwrap().trash;
            if let Err(e) = c.load_media(&api, trash) {
                c.admin_msg(false, e);
            }
            c.admin_msg(true, ok);
        }
        Err(e) => c.admin_msg(false, e),
    });
}

/// Confirmação "Apagar de vez" (só o dono vê o botão; o servidor confere).
pub fn purge(c: &Ctx, id: Id) {
    act(c, "Apagado de vez.", move |api| api.media_purge(id));
}

pub fn wire(window: &MainWindow, ctx: &Ctx) {
    let g = window.global::<Gallery>();
    {
        let c = ctx.clone();
        g.on_show(move |images| {
            {
                let mut s = shown().lock().unwrap();
                s.images = images;
                s.pages = 1;
                s.items.clear();
                s.more = false;
            }
            c.admin_task(|c, api| {
                let trash = shown().lock().unwrap().trash;
                if let Err(e) = c.load_media(&api, trash) {
                    c.admin_msg(false, e);
                }
            });
        });
    }
    {
        let c = ctx.clone();
        g.on_load_more(move || {
            shown().lock().unwrap().pages += 1;
            c.admin_task(|c, api| {
                let trash = shown().lock().unwrap().trash;
                if let Err(e) = c.load_media(&api, trash) {
                    c.admin_msg(false, e);
                }
            });
        });
    }
    {
        let c = ctx.clone();
        g.on_open(move |k| {
            let Some(m) = find(&k) else { return };
            if m.mime.starts_with("image/") {
                open_viewer(&c, m.name, Some(m.source), m.id);
            } else if let Some(api) = c.api() {
                save_as(&c, m.name.clone(), move || api.media_bytes(&m.source, m.id));
            }
        });
    }
    {
        let c = ctx.clone();
        g.on_save(move |k| {
            let (Some(m), Some(api)) = (find(&k), c.api()) else { return };
            save_as(&c, m.name.clone(), move || api.media_bytes(&m.source, m.id));
        });
    }
    {
        let c = ctx.clone();
        g.on_to_trash(move |k| {
            let Some(m) = find(&k) else { return };
            act(&c, "Movido para a Lixeira.", move |api| api.media_trash(&m.source, m.id));
        });
    }
    {
        let c = ctx.clone();
        g.on_restore(move |k| {
            let Some(m) = find(&k) else { return };
            act(&c, "Recuperado.", move |api| api.media_restore(m.id));
        });
    }
    {
        // esvaziar tudo: o servidor confere a senha; errada, o popup fica aberto com o aviso
        let c = ctx.clone();
        g.on_empty_trash(move |password| {
            let password = password.to_string();
            c.admin_task(move |c, api| match api.media_empty_trash(&password) {
                Ok(()) => {
                    let _ = c.ui.upgrade_in_event_loop(|w| w.global::<Gallery>().set_empty_open(false));
                    if let Err(e) = c.load_media(&api, true) {
                        c.admin_msg(false, e);
                    }
                    c.admin_msg(true, "Lixeira esvaziada.");
                }
                Err(e) => {
                    let _ = c.ui.upgrade_in_event_loop(move |w| w.global::<Gallery>().set_empty_msg(e.into()));
                }
            });
        });
    }
    {
        // abre a confirmação; quem executa é `confirm-run` com o tipo 8
        let weak = window.as_weak();
        g.on_ask_purge(move |k| {
            let (Some(w), Some(m)) = (weak.upgrade(), find(&k)) else { return };
            let a = w.global::<Admin>();
            a.set_confirm_title("Apagar de vez".into());
            a.set_confirm_button("Apagar de vez".into());
            a.set_confirm_text(
                format!("Apagar \"{}\" de vez? Os dados saem do banco do servidor e não dá para recuperar.", m.name).into(),
            );
            a.set_confirm_arg(m.id.to_string().into());
            a.set_confirm(8);
        });
    }
}
