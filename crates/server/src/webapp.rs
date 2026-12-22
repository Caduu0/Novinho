//! Entrega o Novinho do navegador (arquivos prontos do crate `client-web`) em `/app/`.
//! A pasta vem de `WEB_DIR` (padrão `/usr/local/share/novinho/web`). Se a pasta não existir,
//! a rota simplesmente não é criada e o resto do servidor segue igual.
//! Mesmo endereço do servidor = sem CORS e sem cookies (o login usa token no cabeçalho).

use axum::{
    http::{header, HeaderValue},
    middleware::map_response,
    response::Response,
    Router,
};
use tower_http::services::{ServeDir, ServeFile};

use crate::app::AppState;

pub fn router() -> Router<AppState> {
    let dir = web_dir();
    let index = std::path::Path::new(&dir).join("index.html");
    if !index.is_file() {
        eprintln!("WEB_DIR sem index.html ({dir}): versão de navegador desligada");
        return Router::new();
    }
    println!("Novinho no navegador em /app/ (arquivos de {dir})");
    // qualquer endereço desconhecido dentro de /app/ cai no index.html (o app decide a tela)
    Router::new().nest_service("/app", ServeDir::new(&dir).precompressed_br().precompressed_gzip().fallback(ServeFile::new(index))).layer(map_response(always_fresh))
}

/// Página, scripts e estilos: o navegador pode guardar, mas pergunta ao servidor antes de usar. Sem isto ele
/// decide sozinho por quanto tempo, e depois de uma atualização mistura arquivo antigo com novo.
async fn always_fresh(mut res: Response) -> Response {
    let kind = res.headers().get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).unwrap_or_default();
    if !kind.starts_with("image/") && !kind.starts_with("font/") {
        res.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    }
    res
}

/// Link "Abrir no navegador" da página de convite (vazio se o site do navegador estiver desligado).
pub fn invite_link(safe_code: &str) -> String {
    if enabled() {
        format!("<a class=\"l\" href=\"/app/convite/{safe_code}\">Criar a conta pelo navegador</a>")
    } else {
        String::new()
    }
}

fn web_dir() -> String {
    std::env::var("WEB_DIR").unwrap_or_else(|_| "/usr/local/share/novinho/web".into())
}

fn enabled() -> bool {
    std::path::Path::new(&web_dir()).join("index.html").is_file()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn scripts_sempre_conferidos_e_imagens_podem_ficar_guardadas() {
        let cache = |kind: &'static str| async move {
            let r = always_fresh(Response::builder().header(header::CONTENT_TYPE, kind).body(Default::default()).unwrap()).await;
            r.headers().get(header::CACHE_CONTROL).cloned()
        };
        for kind in ["text/html", "text/javascript", "application/wasm", "text/css"] {
            assert_eq!(cache(kind).await.unwrap(), "no-cache", "{kind}");
        }
        assert!(cache("image/png").await.is_none());
    }
}
