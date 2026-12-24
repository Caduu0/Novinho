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

/// Telas, artes da marca e letras usadas na página (nome do arquivo -> tipo e bytes).
fn asset(name: &str) -> Option<(&'static str, &'static [u8])> {
    let bytes: &'static [u8] = match name {
        "plateia.svg" => include_bytes!("../web/plateia.svg"),
        "nome.svg" => include_bytes!("../web/nome.svg"),
        "qr.svg" => include_bytes!("../web/qr.svg"),
        "capa.png" => include_bytes!("../web/capa.png"),
        "transmissao.webp" => include_bytes!("../web/transmissao.webp"),
        "call.webp" => include_bytes!("../web/call.webp"),
        "cargos.webp" => include_bytes!("../web/cargos.webp"),
        "aparencia.webp" => include_bytes!("../web/aparencia.webp"),
        "cel-transmissao.webp" => include_bytes!("../web/cel-transmissao.webp"),
        "cel-call.webp" => include_bytes!("../web/cel-call.webp"),
        "cel-inicio.webp" => include_bytes!("../web/cel-inicio.webp"),
        "cel-conversa.webp" => include_bytes!("../web/cel-conversa.webp"),
        "figtree-500.woff2" => include_bytes!("../web/figtree-500.woff2"),
        "figtree-700.woff2" => include_bytes!("../web/figtree-700.woff2"),
        "figtree-800.woff2" => include_bytes!("../web/figtree-800.woff2"),
        _ => return None,
    };
    let mime = match name.rsplit('.').next() {
        Some("svg") => "image/svg+xml",
        Some("webp") => "image/webp",
        Some("woff2") => "font/woff2",
        _ => "image/png",
    };
    Some((mime, bytes))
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
            let ok = match mime {
                "image/svg+xml" => bytes.starts_with(b"<svg"),
                "image/webp" => bytes.starts_with(b"RIFF") && &bytes[8..12] == b"WEBP",
                "font/woff2" => bytes.starts_with(b"wOF2"),
                _ => bytes.starts_with(&[0x89, b'P', b'N', b'G']),
            };
            assert!(ok, "{name} não é do tipo {mime}");
        }
        assert!(asset("../main.rs").is_none());
    }

    #[test]
    fn page_downloads_the_installer_and_says_an_invite_is_needed() {
        assert!(PAGE.contains("https://github.com/Caduu0/Novinho-Releases/releases/latest/download/Novinho-Setup.exe"));
        // endereço fixo: a release "android" é separada e nunca pode ser a "latest" (é dela que o app de Windows se atualiza)
        assert!(PAGE.contains("https://github.com/Caduu0/Novinho-Releases/releases/download/android/Novinho.apk"));
        assert!(!PAGE.contains("releases/latest/download/Novinho.apk"));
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
