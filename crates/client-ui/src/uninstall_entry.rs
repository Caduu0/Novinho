//! A linha do Novinho na lista de programas do Windows (Painel de Controle e Configurações > Aplicativos).
//! Quem escreve é o instalador; a atualização automática só troca o exe. Então o app acerta, ao abrir, o nome
//! (instaladores até o 0.9.5 gravavam "Novinho versão X") e a versão, que ficava parada na da instalação.
use std::path::Path;

use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegGetValueW, RegOpenKeyExW, RegSetValueExW, HKEY, HKEY_CURRENT_USER, KEY_QUERY_VALUE, KEY_SET_VALUE, REG_DWORD, REG_SZ, RRF_RT_REG_DWORD,
    RRF_RT_REG_SZ,
};

/// Chave que o Inno Setup cria: o `AppId` do instalador + "_is1".
const KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\{6F1E3A52-8C4B-4D7A-9B21-5A0E7C9D4F13}_is1";
const NAME: &str = "Novinho";

/// Acerta a linha da instalação deste exe. Cópias de teste ou de desenvolvimento não mexem em nada.
pub fn refresh() {
    std::thread::spawn(|| {
        if let Ok(exe) = std::env::current_exe() {
            fix(KEY, &exe, env!("CARGO_PKG_VERSION"));
        }
    });
}

/// Devolve se algo mudou. Só abre a chave que já existe (nunca cria outra linha na lista) e só se ela for da
/// pasta deste exe. É do usuário atual: não precisa de administrador.
fn fix(key: &str, exe: &Path, version: &str) -> bool {
    let mut h: HKEY = std::ptr::null_mut();
    if unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(key).as_ptr(), 0, KEY_QUERY_VALUE | KEY_SET_VALUE, &mut h) } != 0 {
        return false;
    }
    let mut changed = false;
    if ours(h, exe) {
        changed |= set_text(h, "DisplayName", NAME);
        changed |= set_text(h, "DisplayVersion", version);
        // o instalador grava os números nestes quatro
        let mut parts = version.split('.').map_while(|p| p.parse::<u32>().ok());
        if let (Some(major), Some(minor)) = (parts.next(), parts.next()) {
            for (name, n) in [("MajorVersion", major), ("VersionMajor", major), ("MinorVersion", minor), ("VersionMinor", minor)] {
                changed |= set_number(h, name, n);
            }
        }
    }
    unsafe { RegCloseKey(h) };
    changed
}

fn ours(h: HKEY, exe: &Path) -> bool {
    let (Some(dir), Some(here)) = (text(h, "InstallLocation"), exe.parent()) else { return false };
    matches!((std::fs::canonicalize(dir), std::fs::canonicalize(here)), (Ok(a), Ok(b)) if a == b)
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn text(h: HKEY, name: &str) -> Option<String> {
    let mut buf = [0u16; 1024];
    let mut size = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(h, std::ptr::null(), wide(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), buf.as_mut_ptr().cast(), &mut size) };
    (r == 0).then(|| String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())]))
}

fn number(h: HKEY, name: &str) -> Option<u32> {
    let (mut n, mut size) = (0u32, 4u32);
    let r = unsafe { RegGetValueW(h, std::ptr::null(), wide(name).as_ptr(), RRF_RT_REG_DWORD, std::ptr::null_mut(), (&mut n as *mut u32).cast(), &mut size) };
    (r == 0).then_some(n)
}

fn set_text(h: HKEY, name: &str, v: &str) -> bool {
    let data = wide(v);
    text(h, name).as_deref() != Some(v) && unsafe { RegSetValueExW(h, wide(name).as_ptr(), 0, REG_SZ, data.as_ptr().cast(), (data.len() * 2) as u32) } == 0
}

fn set_number(h: HKEY, name: &str, n: u32) -> bool {
    number(h, name) != Some(n) && unsafe { RegSetValueExW(h, wide(name).as_ptr(), 0, REG_DWORD, (&n as *const u32).cast(), 4) } == 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Registry::{RegCreateKeyW, RegDeleteTreeW};

    #[test]
    fn a_linha_antiga_ganha_o_nome_limpo_e_a_versao_atual() {
        let key = format!(r"Software\Novinho-teste-{}", std::process::id());
        let dir = std::env::temp_dir().join(format!("novinho-lista-{}", std::process::id()));
        let other = dir.join("outra");
        std::fs::create_dir_all(&other).unwrap();
        let exe = dir.join("Novinho.exe");
        let mut h: HKEY = std::ptr::null_mut();

        assert!(!fix(&key, &exe, "0.9.6"), "sem instalação não há o que acertar");
        assert_ne!(unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, wide(&key).as_ptr(), 0, KEY_QUERY_VALUE, &mut h) }, 0, "não pode criar linha nova");

        assert_eq!(unsafe { RegCreateKeyW(HKEY_CURRENT_USER, wide(&key).as_ptr(), &mut h) }, 0);
        set_text(h, "DisplayName", "Novinho versão 0.8.0");
        set_text(h, "DisplayVersion", "0.8.0");
        set_text(h, "UninstallString", "\"C:\\x\\unins000.exe\"");
        set_number(h, "VersionMinor", 8);
        set_text(h, "InstallLocation", &format!("{}\\", other.display()));
        assert!(!fix(&key, &exe, "0.9.6"), "instalação de outra pasta fica como está");
        assert_eq!(text(h, "DisplayName").unwrap(), "Novinho versão 0.8.0");

        set_text(h, "InstallLocation", &format!("{}\\", dir.display()));
        assert!(fix(&key, &exe, "0.9.6"));
        assert_eq!(text(h, "DisplayName").unwrap(), "Novinho");
        assert_eq!(text(h, "DisplayVersion").unwrap(), "0.9.6");
        assert_eq!((number(h, "VersionMajor"), number(h, "VersionMinor")), (Some(0), Some(9)));
        assert_eq!(text(h, "UninstallString").unwrap(), "\"C:\\x\\unins000.exe\"");
        assert!(!fix(&key, &exe, "0.9.6"), "na segunda vez não há o que mudar");

        unsafe {
            RegCloseKey(h);
            RegDeleteTreeW(HKEY_CURRENT_USER, wide(&key).as_ptr());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_chave_e_o_nome_sao_os_do_instalador() {
        let iss = include_str!("../../../installer/novinho.iss");
        let id = KEY.rsplit('\\').next().unwrap().trim_end_matches("_is1");
        assert!(iss.lines().any(|l| l.trim() == format!("AppId={{{id}")));
        assert!(iss.lines().any(|l| l.trim() == format!("UninstallDisplayName={NAME}")));
    }
}
