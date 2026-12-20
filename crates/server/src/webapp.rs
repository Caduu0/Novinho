//! Entrega o Novinho do navegador (arquivos prontos do crate `client-web`) em `/app/`.
//! A pasta vem de `WEB_DIR` (padrão `/usr/local/share/novinho/web`). Se a pasta não existir,
//! a rota simplesmente não é criada e o resto do servidor segue igual.
//! Mesmo endereço do servidor = sem CORS e sem cookies (o login usa token no cabeçalho).

use axum::Router;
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
    Router::new().nest_service("/app", ServeDir::new(&dir).precompressed_br().precompressed_gzip().fallback(ServeFile::new(index)))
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
