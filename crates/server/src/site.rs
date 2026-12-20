//! Página inicial pública (a "landing page") e as imagens dela. Tudo embutido no servidor.

use axum::{
    extract::Path,
    http::{header, StatusCode},
    response::{Html, IntoResponse, Response},
    routing::get,
    Router,
};

use crate::app::AppState;

const PAGE: &str = include_str!("../web/index.html");

/// Telas do app usadas na página (nome do arquivo, tipo, bytes).
fn asset(name: &str) -> Option<(&'static str, &'static [u8])> {
    let bytes: &'static [u8] = match name {
        "chat.png" => include_bytes!("../web/chat.png"),
        "celular.png" => include_bytes!("../web/celular.png"),
        "call.png" => include_bytes!("../web/call.png"),
        "transmissao.png" => include_bytes!("../web/transmissao.png"),
        "cargos.png" => include_bytes!("../web/cargos.png"),
        "fundo.png" => include_bytes!("../web/fundo.png"),
        _ => return None,
    };
    Some(("image/png", bytes))
}

pub fn router() -> Router<AppState> {
    Router::new().route("/", get(page)).route("/lp/{file}", get(image))
}

async fn page() -> Html<&'static str> {
    Html(PAGE)
}

async fn image(Path(file): Path<String>) -> Response {
    match asset(&file) {
        Some((mime, bytes)) => ([(header::CONTENT_TYPE, mime), (header::CACHE_CONTROL, "public, max-age=3600")], bytes).into_response(),
        None => StatusCode::NOT_FOUND.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Todo caminho entre aspas que começa com `prefix` dentro da página.
    fn quoted(prefix: &str) -> Vec<String> {
        PAGE.match_indices(prefix)
            .map(|(i, _)| PAGE[i..].split(['"', '\'', ')']).next().unwrap_or_default().to_string())
            .collect()
    }

    #[test]
    fn every_image_of_the_page_is_served() {
        let used = quoted("/lp/");
        assert!(used.len() >= 5, "a página deve usar as telas do app: {used:?}");
        for path in used {
            let name = path.rsplit('/').next().unwrap();
            let (mime, bytes) = asset(name).unwrap_or_else(|| panic!("falta a imagem {name}"));
            assert_eq!(mime, "image/png");
            assert!(bytes.starts_with(&[0x89, b'P', b'N', b'G']), "{name} não é PNG");
        }
        assert!(asset("../main.rs").is_none());
    }

    #[test]
    fn page_downloads_the_installer_and_says_an_invite_is_needed() {
        assert!(PAGE.contains("https://github.com/Caduu0/Novinho-Releases/releases/latest/download/Novinho-Setup.exe"));
        assert!(PAGE.contains("precisa de um convite"));
        assert!(PAGE.contains("Windows"));
    }

    #[test]
    fn in_page_links_point_to_sections_that_exist() {
        for link in PAGE.split("href=\"#").skip(1) {
            let id = link.split('"').next().unwrap();
            assert!(id.is_empty() || PAGE.contains(&format!("id=\"{id}\"")), "âncora sem destino: #{id}");
        }
    }
}
