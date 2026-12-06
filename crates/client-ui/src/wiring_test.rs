//! Garante que todo botão do app tem código por trás: um `callback` de um `global` do Slint sem
//! `on_...` no Rust compila sem erro e simplesmente não faz nada (foi o que quebrou os "Excluir").

const STATE: &str = include_str!("../ui/state.slint");

fn rust_sources() -> String {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok())
        .collect()
}

/// `global.callback` de tudo que o state.slint declara (menos os resolvidos no próprio Slint).
fn global_callbacks() -> Vec<(String, String)> {
    let mut global = String::new();
    let mut out = Vec::new();
    for line in STATE.lines() {
        let t = line.trim();
        if let Some(rest) = t.strip_prefix("export global ") {
            global = rest.split_whitespace().next().unwrap_or_default().to_string();
        } else if t.starts_with("export ") {
            global.clear();
        } else if let Some(rest) = t.strip_prefix("callback ").or_else(|| t.strip_prefix("pure callback ")) {
            if !global.is_empty() && !t.contains("<=>") && !t.contains("=>") {
                let name: String = rest.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
                out.push((global.clone(), name));
            }
        }
    }
    out
}

#[test]
fn todo_callback_tem_codigo_no_rust() {
    let rust = rust_sources();
    let all = global_callbacks();
    assert!(all.len() > 50, "a leitura do state.slint falhou: {}", all.len());
    let missing: Vec<String> = all
        .iter()
        .filter(|(_, name)| {
            let needle = format!(".on_{}(", name.replace('-', "_"));
            !rust.contains(&needle)
        })
        .map(|(g, n)| format!("{g}.{n}"))
        .collect();
    assert!(missing.is_empty(), "sem código no Rust: {missing:?}");
}
