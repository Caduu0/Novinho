fn main() {
    slint_build::compile("ui/main.slint").expect("falha ao compilar .slint");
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
