//! Atualização automática. O CI publica, no repositório público de releases, o `Novinho.exe` e um
//! `latest.json` ({version, url, sha256}). O app lê o manifesto, baixa o exe novo, confere o SHA-256
//! e troca o exe em uso (o Windows deixa RENOMEAR um exe rodando, não sobrescrever).
use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// Repositório público só de releases (sem código).
pub const RELEASES_REPO: &str = "Caduu0/Novinho-Releases";
pub const MANIFEST_URL: &str = "https://github.com/Caduu0/Novinho-Releases/releases/latest/download/latest.json";
/// Versão deste executável.
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Release {
    pub version: String,
    pub url: String,
    pub sha256: String,
    /// O que mudou, escrito para os membros (vem do `patch-notes.json`). Releases antigas não têm.
    #[serde(default, deserialize_with = "lenient_notes", skip_serializing_if = "Option::is_none")]
    pub notes: Option<Notes>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Notes {
    pub intro: String,
    pub news: Vec<Note>,
    pub fixes: Vec<Note>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Note {
    /// Número do ícone (ver `icon.slint`).
    pub icon: u8,
    pub title: String,
    pub text: String,
}

/// Notas escritas errado nunca podem impedir a atualização: nesse caso ela vai sem elas.
fn lenient_notes<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Notes>, D::Error> {
    let v = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(v).ok())
}

/// "1.2.3" (ou "v1.2.3") -> (1,2,3). Partes ausentes valem 0; lixo = None.
pub fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let s = s.trim().trim_start_matches('v');
    let core = s.split(['-', '+']).next()?;
    let mut it = core.split('.');
    let a = it.next()?.parse().ok()?;
    let b = it.next().map_or(Some(0), |x| x.parse().ok())?;
    let c = it.next().map_or(Some(0), |x| x.parse().ok())?;
    if it.next().is_some() {
        return None;
    }
    Some((a, b, c))
}

pub fn is_newer(candidate: &str, current: &str) -> bool {
    match (parse_version(candidate), parse_version(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// O manifesto só pode apontar para o nosso repositório de releases, por HTTPS.
fn url_allowed(url: &str) -> bool {
    // Só para testar a atualização contra um servidor local (variável de ambiente, nunca no uso normal).
    if dev_mode() {
        return url.starts_with("http://127.0.0.1");
    }
    url.starts_with(&format!("https://github.com/{RELEASES_REPO}/releases/download/"))
}

/// Valida o manifesto e devolve a release se for mais nova que `current`.
pub fn pick_release(json: &str, current: &str) -> Option<Release> {
    let r: Release = serde_json::from_str(json.trim_start_matches('\u{feff}')).ok()?;
    let hex_ok = r.sha256.len() == 64 && r.sha256.chars().all(|c| c.is_ascii_hexdigit());
    (hex_ok && url_allowed(&r.url) && is_newer(&r.version, current)).then_some(r)
}

fn dev_mode() -> bool {
    std::env::var("NOVINHO_UPDATE_DEV").is_ok_and(|v| v == "1")
}

fn manifest_url() -> String {
    match std::env::var("NOVINHO_UPDATE_MANIFEST") {
        Ok(u) if dev_mode() && !u.is_empty() => u,
        _ => MANIFEST_URL.to_string(),
    }
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout_connect(Duration::from_secs(10)).timeout_read(Duration::from_secs(30)).build()
}

/// Procura versão nova. `Ok(None)` = já está atualizado.
pub fn check() -> Result<Option<Release>, String> {
    let body = agent()
        .get(&manifest_url())
        .set("User-Agent", "Novinho")
        .call()
        .map_err(|e| format!("verificar atualização: {e}"))?
        .into_string()
        .map_err(|e| e.to_string())?;
    Ok(pick_release(&body, CURRENT_VERSION))
}

/// A release em JSON (o mesmo formato do manifesto), para guardar nas preferências.
pub fn to_manifest(r: &Release) -> String {
    serde_json::to_string(r).unwrap_or_default()
}

pub fn sha256_hex(data: &[u8]) -> String {
    Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
}

/// Baixa para `dest`, confere o SHA-256 e só então deixa o arquivo no lugar (senão apaga).
pub fn download(rel: &Release, dest: &Path, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    let resp = agent().get(&rel.url).set("User-Agent", "Novinho").call().map_err(|e| format!("baixar: {e}"))?;
    let total: u64 = resp.header("Content-Length").and_then(|v| v.parse().ok()).unwrap_or(0);
    let mut reader = resp.into_reader();
    let tmp = dest.with_extension("part");
    let mut out = std::fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let (mut hasher, mut buf, mut done) = (Sha256::new(), vec![0u8; 64 * 1024], 0u64);
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("baixar: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        progress(done, total);
    }
    drop(out);
    let got: String = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if !got.eq_ignore_ascii_case(&rel.sha256) {
        let _ = std::fs::remove_file(&tmp);
        return Err("o arquivo baixado não confere com o SHA-256 publicado; atualização cancelada".into());
    }
    let _ = std::fs::remove_file(dest);
    std::fs::rename(&tmp, dest).map_err(|e| e.to_string())
}

/// Troca o exe em uso pelo novo: renomeia o atual para `.old`, move o novo para o lugar.
/// Se algo falhar no meio, desfaz.
pub fn swap_in(current: &Path, new: &Path) -> Result<PathBuf, String> {
    let old = current.with_extension("old.exe");
    let _ = std::fs::remove_file(&old);
    std::fs::rename(current, &old).map_err(|e| format!("preparar troca: {e}"))?;
    if let Err(e) = std::fs::rename(new, current) {
        let _ = std::fs::rename(&old, current);
        return Err(format!("instalar atualização: {e}"));
    }
    Ok(old)
}

/// Apaga o `.old` deixado por uma atualização anterior.
pub fn cleanup_old(current: &Path) {
    let _ = std::fs::remove_file(current.with_extension("old.exe"));
}

/// Onde o exe novo é baixado (ao lado do atual, para o rename ficar no mesmo disco).
pub fn staging_path(current: &Path) -> PathBuf {
    current.with_extension("new.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

    fn manifest(version: &str, url: &str, sha: &str) -> String {
        format!(r#"{{"version":"{version}","url":"{url}","sha256":"{sha}"}}"#)
    }

    #[test]
    fn versions_compare_numerically() {
        assert!(is_newer("0.10.0", "0.9.9"));
        assert!(is_newer("v1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(is_newer("1.2", "1.1.9"));
        assert!(!is_newer("lixo", "0.1.0"));
        assert!(!is_newer("1.2.3.4", "0.1.0"));
    }

    #[test]
    fn patch_notes_come_along_and_never_block_the_update() {
        let ok = "https://github.com/Caduu0/Novinho-Releases/releases/download/v0.2.0/Novinho.exe";
        let with = |notes: &str| format!(r#"{{"version":"0.2.0","url":"{ok}","sha256":"{SHA}","notes":{notes}}}"#);
        let r = pick_release(&with(r#"{"intro":"oi","news":[{"icon":5,"title":"Sons","text":"novos"}]}"#), "0.1.0").unwrap();
        assert_eq!(r.notes.as_ref().unwrap().news[0].title, "Sons");
        // volta igual das preferências
        assert_eq!(pick_release(&to_manifest(&r), "0.1.0"), Some(r));
        assert!(pick_release(&with("\"texto solto\""), "0.1.0").unwrap().notes.is_none());
        assert!(pick_release(&manifest("0.2.0", ok, SHA), "0.1.0").unwrap().notes.is_none());
    }

    #[test]
    fn the_notes_file_of_the_repo_is_readable() {
        let n: Notes = serde_json::from_str(include_str!("../../../patch-notes.json")).unwrap();
        assert!(!n.intro.is_empty() && !n.news.is_empty());
        assert!(n.news.iter().chain(&n.fixes).all(|x| !x.title.is_empty() && !x.text.is_empty()));
    }

    #[test]
    fn manifest_accepts_only_our_repo_and_valid_hash() {
        let ok = "https://github.com/Caduu0/Novinho-Releases/releases/download/v0.2.0/Novinho.exe";
        assert!(pick_release(&manifest("0.2.0", ok, SHA), "0.1.0").is_some());
        assert!(pick_release(&manifest("0.1.0", ok, SHA), "0.1.0").is_none(), "mesma versão");
        assert!(pick_release(&manifest("0.2.0", "https://evil.example/Novinho.exe", SHA), "0.1.0").is_none());
        assert!(pick_release(&manifest("0.2.0", "http://github.com/Caduu0/Novinho-Releases/releases/download/x", SHA), "0.1.0").is_none());
        assert!(pick_release(&manifest("0.2.0", ok, "abc"), "0.1.0").is_none());
        assert!(pick_release("{{{", "0.1.0").is_none());
    }

    #[test]
    fn sha256_of_empty_input() {
        assert_eq!(sha256_hex(b""), SHA);
    }

    #[test]
    fn swap_replaces_and_keeps_old() {
        let d = std::env::temp_dir().join(format!("novinho-swap-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let (cur, new) = (d.join("Novinho.exe"), d.join("Novinho.new.exe"));
        std::fs::write(&cur, b"velho").unwrap();
        std::fs::write(&new, b"novo").unwrap();
        let old = swap_in(&cur, &new).unwrap();
        assert_eq!(std::fs::read(&cur).unwrap(), b"novo");
        assert_eq!(std::fs::read(&old).unwrap(), b"velho");
        assert!(!new.exists());
        cleanup_old(&cur);
        assert!(!old.exists());
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn swap_rolls_back_when_new_is_missing() {
        let d = std::env::temp_dir().join(format!("novinho-swap2-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let cur = d.join("Novinho.exe");
        std::fs::write(&cur, b"velho").unwrap();
        assert!(swap_in(&cur, &d.join("nao-existe.exe")).is_err());
        assert_eq!(std::fs::read(&cur).unwrap(), b"velho", "o exe atual volta ao lugar");
        let _ = std::fs::remove_dir_all(&d);
    }
}
