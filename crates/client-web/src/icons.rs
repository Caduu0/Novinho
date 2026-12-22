//! Ícones próprios do Novinho (os mesmos desenhos do app de PC), embutidos no wasm. Traço grosso;
//! o que está ligado ou escolhido usa a versão preenchida (`nome-fill`). Nada de emoji na interface.
use leptos::prelude::*;

pub fn svg(name: &str) -> &'static str {
    match name {
        "alert" => include_str!("../icons/alert.svg"),
        "angle-left" => include_str!("../icons/angle-left.svg"),
        "angle-right" => include_str!("../icons/angle-right.svg"),
        "angle-small-down" => include_str!("../icons/angle-small-down.svg"),
        "angle-small-up" => include_str!("../icons/angle-small-up.svg"),
        "arrow-left" => include_str!("../icons/arrow-left.svg"),
        "ban" => include_str!("../icons/ban.svg"),
        "bell" => include_str!("../icons/bell.svg"),
        "bell-fill" => include_str!("../icons/bell-fill.svg"),
        "bolt" => include_str!("../icons/bolt.svg"),
        "bulb" => include_str!("../icons/bulb.svg"),
        "bulb-fill" => include_str!("../icons/bulb-fill.svg"),
        "camera" => include_str!("../icons/camera.svg"),
        "camera-fill" => include_str!("../icons/camera-fill.svg"),
        "camera-off" => include_str!("../icons/camera-off.svg"),
        "check" => include_str!("../icons/check.svg"),
        "check-mark" => include_str!("../icons/check-mark.svg"),
        "close" => include_str!("../icons/close.svg"),
        "copy" => include_str!("../icons/copy.svg"),
        "crown" => include_str!("../icons/crown.svg"),
        "crown-fill" => include_str!("../icons/crown-fill.svg"),
        "diamond" => include_str!("../icons/diamond.svg"),
        "dots" => include_str!("../icons/dots.svg"),
        "expand" => include_str!("../icons/expand.svg"),
        "eye" => include_str!("../icons/eye.svg"),
        "eye-fill" => include_str!("../icons/eye-fill.svg"),
        "eye-off" => include_str!("../icons/eye-off.svg"),
        "file" => include_str!("../icons/file.svg"),
        "file-text" => include_str!("../icons/file-text.svg"),
        "file-text-fill" => include_str!("../icons/file-text-fill.svg"),
        "folder" => include_str!("../icons/folder.svg"),
        "folder-cog" => include_str!("../icons/folder-cog.svg"),
        "folder-cog-fill" => include_str!("../icons/folder-cog-fill.svg"),
        "gear" => include_str!("../icons/gear.svg"),
        "grip-dots-vertical" => include_str!("../icons/grip-dots-vertical.svg"),
        "hangup" => include_str!("../icons/hangup.svg"),
        "hash" => include_str!("../icons/hash.svg"),
        "headphones" => include_str!("../icons/headphones.svg"),
        "headphones-off" => include_str!("../icons/headphones-off.svg"),
        "headset-x" => include_str!("../icons/headset-x.svg"),
        "heart" => include_str!("../icons/heart.svg"),
        "id" => include_str!("../icons/id.svg"),
        "image" => include_str!("../icons/image.svg"),
        "image-add" => include_str!("../icons/image-add.svg"),
        "info" => include_str!("../icons/info.svg"),
        "key" => include_str!("../icons/key.svg"),
        "keyboard" => include_str!("../icons/keyboard.svg"),
        "laptop" => include_str!("../icons/laptop.svg"),
        "laptop-fill" => include_str!("../icons/laptop-fill.svg"),
        "lock" => include_str!("../icons/lock.svg"),
        "logout" => include_str!("../icons/logout.svg"),
        "mail" => include_str!("../icons/mail.svg"),
        "mail-fill" => include_str!("../icons/mail-fill.svg"),
        "menu-burger" => include_str!("../icons/menu-burger.svg"),
        "message" => include_str!("../icons/message.svg"),
        "mic" => include_str!("../icons/mic.svg"),
        "mic-alert" => include_str!("../icons/mic-alert.svg"),
        "mic-fill" => include_str!("../icons/mic-fill.svg"),
        "mic-off" => include_str!("../icons/mic-off.svg"),
        "mobile" => include_str!("../icons/mobile.svg"),
        "palette" => include_str!("../icons/palette.svg"),
        "palette-fill" => include_str!("../icons/palette-fill.svg"),
        "paperclip" => include_str!("../icons/paperclip.svg"),
        "pencil" => include_str!("../icons/pencil.svg"),
        "photo-camera" => include_str!("../icons/photo-camera.svg"),
        "pin" => include_str!("../icons/pin.svg"),
        "pin-fill" => include_str!("../icons/pin-fill.svg"),
        "plus" => include_str!("../icons/plus.svg"),
        "reply" => include_str!("../icons/reply.svg"),
        "screen" => include_str!("../icons/screen.svg"),
        "screen-fill" => include_str!("../icons/screen-fill.svg"),
        "search" => include_str!("../icons/search.svg"),
        "send" => include_str!("../icons/send.svg"),
        "shield" => include_str!("../icons/shield.svg"),
        "shield-fill" => include_str!("../icons/shield-fill.svg"),
        "shrink" => include_str!("../icons/shrink.svg"),
        "signal" => include_str!("../icons/signal.svg"),
        "sliders" => include_str!("../icons/sliders.svg"),
        "smile" => include_str!("../icons/smile.svg"),
        "smile-fill" => include_str!("../icons/smile-fill.svg"),
        "star" => include_str!("../icons/star.svg"),
        "trash" => include_str!("../icons/trash.svg"),
        "users" => include_str!("../icons/users.svg"),
        "users-fill" => include_str!("../icons/users-fill.svg"),
        "volume" => include_str!("../icons/volume.svg"),
        "volume-low" => include_str!("../icons/volume-low.svg"),
        "volume-off" => include_str!("../icons/volume-off.svg"),
        "wave" => include_str!("../icons/wave.svg"),
        _ => "",
    }
}

/// Ícone em linha; herda a cor do texto (currentColor).
#[component]
pub fn I(#[prop(into)] n: String, #[prop(optional, into)] class: String) -> impl IntoView {
    view! { <span class=format!("i {class}") inner_html=svg(&n) aria-hidden="true"></span> }
}

/// Ícone que muda com o estado: preenchido quando `on`, só o traço quando não.
#[component]
pub fn IOn(n: &'static str, #[prop(into)] on: Signal<bool>, #[prop(optional, into)] class: String) -> impl IntoView {
    view! { <span class=format!("i {class}") inner_html=move || filled(n, on.get()) aria-hidden="true"></span> }
}

/// A versão preenchida, quando existe; senão o próprio desenho.
fn filled(n: &str, on: bool) -> &'static str {
    match svg(&format!("{n}-fill")) {
        f if on && !f.is_empty() => f,
        _ => svg(n),
    }
}
