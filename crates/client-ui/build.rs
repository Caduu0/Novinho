fn main() {
    slint_build::compile("ui/main.slint").expect("falha ao compilar .slint");
    // commit curto embutido no app (aparece ao lado da versão na barra de título)
    let commit = std::process::Command::new("git")
        .args(["rev-parse", "--short=7", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "dev".into());
    println!("cargo:rustc-env=NOVINHO_COMMIT={commit}");
    println!("cargo:rerun-if-changed=../../.git/HEAD");
    // ícone do executável (Windows)
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        res.set_icon("../../assets/logo.ico");
        res.set("ProductName", "Novinho");
        res.set("FileDescription", "Novinho");
        if let Err(e) = res.compile() {
            println!("cargo:warning=nao foi possivel embutir o icone: {e}");
        }
    }
}
