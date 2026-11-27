//! Anexos do chat: tipos e as regras que o app e o servidor precisam aplicar igual.

use serde::{Deserialize, Serialize};

use crate::{Id, Message};

/// Limite de um anexo sem a permissão "Ignorar limites".
pub const ATTACH_MAX: usize = 2 * 1024 * 1024;
/// Teto de um anexo com a permissão (os bytes ficam no banco).
pub const ATTACH_MAX_UNLIMITED: usize = 25 * 1024 * 1024;

/// Anexo de uma mensagem. `removed`: foi para a Lixeira ou apagado de vez (sem nome nem bytes).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: Id,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub image: bool,
    #[serde(default)]
    pub removed: bool,
}

/// Parte em JSON do envio de anexo (os bytes vêm logo depois, no mesmo corpo).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachMeta {
    pub name: String,
    #[serde(default)]
    pub content: String,
}

/// Máximo de arquivos num envio e de bytes somados (os bytes ficam na memória do servidor).
pub const ATTACH_BATCH_MAX: usize = 10;
pub const ATTACH_BATCH_BYTES: usize = 100 * 1024 * 1024;

/// Envio de vários anexos: o JSON diz os nomes e tamanhos, e os bytes vêm colados, na mesma ordem.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachBatchMeta {
    #[serde(default)]
    pub content: String,
    pub files: Vec<AttachBatchFile>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachBatchFile {
    pub name: String,
    pub size: usize,
}

/// Um arquivo que o servidor recusou, com a frase para mostrar.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttachRejected {
    pub name: String,
    pub reason: String,
}

/// Resposta do envio em lote: a mensagem (se algum arquivo passou) e o que ficou de fora.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttachBatchResp {
    pub message: Option<Message>,
    pub rejected: Vec<AttachRejected>,
}

/// Corpo do envio: `[u32 LE: tamanho do JSON][JSON][bytes do arquivo]`.
pub fn pack_upload(meta_json: &[u8], bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(4 + meta_json.len() + bytes.len());
    out.extend_from_slice(&(meta_json.len() as u32).to_le_bytes());
    out.extend_from_slice(meta_json);
    out.extend_from_slice(bytes);
    out
}

/// Separa (JSON, bytes) de um corpo montado por `pack_upload`.
pub fn unpack_upload(body: &[u8]) -> Option<(&[u8], &[u8])> {
    let len = u32::from_le_bytes(body.get(..4)?.try_into().ok()?) as usize;
    let rest = &body[4..];
    (len <= rest.len()).then(|| rest.split_at(len))
}

/// Tipo de imagem pelos primeiros bytes (a extensão não vale nada aqui).
pub fn image_mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(&[0x89, b'P', b'N', b'G']) {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else if b.len() > 12 && &b[0..4] == b"RIFF" && &b[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Programas, scripts e atalhos que o Windows executa ao abrir.
const BLOCKED: &[&str] = &[
    "appx", "appxbundle", "application", "bat", "chm", "cmd", "com", "cpl", "diagcab", "dll", "exe", "gadget", "hta",
    "inf", "ins", "isp", "jar", "js", "jse", "lnk", "msc", "msh", "msi", "msix", "msixbundle", "msp", "mst", "pif",
    "ps1", "ps1xml", "psc1", "psd1", "psm1", "py", "pyw", "reg", "scf", "scr", "sct", "settingcontent-ms", "sh", "sys",
    "url", "vb", "vbe", "vbs", "website", "ws", "wsc", "wsf", "wsh",
];

/// Nome seguro para guardar e salvar: sem caminho, sem caracteres de controle nem os que invertem o
/// texto (disfarçam a extensão), sem ponto ou espaço no fim (o Windows os ignora). Até 120 letras.
pub fn clean_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let invisible = |c: char| matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}');
    let kept: String = base
        .chars()
        .filter(|c| !c.is_control() && !invisible(*c))
        .map(|c| if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') { '_' } else { c })
        .collect();
    let trimmed = kept.trim_matches([' ', '.']);
    if trimmed.is_empty() {
        return "arquivo".into();
    }
    let total = trimmed.chars().count();
    if total <= 120 {
        return trimmed.into();
    }
    // corta o meio e mantém a extensão
    match trimmed.rsplit_once('.') {
        Some((stem, ext)) if ext.chars().count() <= 20 => {
            let keep = 119 - ext.chars().count();
            format!("{}.{ext}", stem.chars().take(keep).collect::<String>())
        }
        _ => trimmed.chars().take(120).collect(),
    }
}

/// O nome (já ou ainda não limpo) é de um programa ou script?
pub fn is_blocked_name(name: &str) -> bool {
    clean_file_name(name).rsplit_once('.').is_some_and(|(_, ext)| BLOCKED.contains(&ext.to_ascii_lowercase().as_str()))
}

/// O que o servidor aceita. `Err` é a frase mostrada para a pessoa.
pub fn check_upload(name: &str, size: usize, unlimited: bool) -> Result<(), &'static str> {
    if size == 0 {
        return Err("arquivo vazio");
    }
    if size > ATTACH_MAX_UNLIMITED {
        return Err("arquivo grande demais (máximo 25 MB)");
    }
    if !unlimited {
        if size > ATTACH_MAX {
            return Err("arquivo maior que 2 MB");
        }
        if is_blocked_name(name) {
            return Err("programas e scripts não podem ser enviados");
        }
    }
    Ok(())
}

/// Ações do log que são uso do dia a dia ("Atividade"); todo o resto é "Administrativos".
pub const ACTIVITY_ACTIONS: [&str; 5] = ["voice_join", "voice_leave", "login_ok", "message_edit", "message_delete"];

/// Item da Galeria ou da Lixeira. `source`: "media", "avatar", "banner" ou "print"
/// (com `id`, identifica o item). `kind`: "chat", "avatar", "banner" ou "print".
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaItem {
    pub source: String,
    pub id: Id,
    pub kind: String,
    pub name: String,
    pub mime: String,
    pub size: i64,
    /// Quem enviou (nome de usuário).
    pub owner: String,
    /// Onde estava (canal, pedido de melhoria...).
    pub origin: String,
    /// Unix ms: envio (Galeria) ou ida para a Lixeira (Lixeira). 0 = desconhecido.
    pub at: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_cannot_escape_or_disguise() {
        assert_eq!(clean_file_name("..\\..\\Windows\\a.txt"), "a.txt");
        assert_eq!(clean_file_name("../../etc/passwd"), "passwd");
        assert_eq!(clean_file_name("foto\u{202e}gnp.exe"), "fotognp.exe");
        assert_eq!(clean_file_name("virus.exe. . "), "virus.exe");
        assert_eq!(clean_file_name("a:b?.txt"), "a_b_.txt");
        assert_eq!(clean_file_name("..."), "arquivo");
        let long = format!("{}.pdf", "a".repeat(300));
        let cut = clean_file_name(&long);
        assert!(cut.chars().count() <= 120 && cut.ends_with(".pdf"), "{cut}");
    }

    #[test]
    fn programs_are_blocked_whatever_the_disguise() {
        for n in ["a.exe", "A.EXE", "a.exe.", "a.exe ", "foto.png.bat", "x.Ps1", "atalho.lnk"] {
            assert!(is_blocked_name(n), "{n}");
        }
        for n in ["a.pdf", "exe.zip", "foto.png", "sem_extensao", "a.docx"] {
            assert!(!is_blocked_name(n), "{n}");
        }
    }

    #[test]
    fn limits_depend_on_the_permission() {
        assert!(check_upload("a.pdf", ATTACH_MAX, false).is_ok());
        assert_eq!(check_upload("a.pdf", ATTACH_MAX + 1, false), Err("arquivo maior que 2 MB"));
        assert!(check_upload("a.pdf", ATTACH_MAX + 1, true).is_ok());
        assert!(check_upload("a.pdf", ATTACH_MAX_UNLIMITED + 1, true).is_err());
        assert!(check_upload("a.exe", 10, false).is_err());
        assert!(check_upload("a.exe", 10, true).is_ok());
        assert!(check_upload("a.pdf", 0, true).is_err());
    }

    #[test]
    fn upload_body_round_trips_and_rejects_lies() {
        let body = pack_upload(b"{}", b"abc");
        assert_eq!(unpack_upload(&body), Some((&b"{}"[..], &b"abc"[..])));
        assert_eq!(unpack_upload(&[9, 0, 0, 0, 1]), None);
        assert_eq!(unpack_upload(&[1, 0]), None);
    }

    #[test]
    fn image_type_comes_from_the_bytes() {
        assert_eq!(image_mime(&[0x89, b'P', b'N', b'G', 0]), Some("image/png"));
        assert_eq!(image_mime(b"GIF89a"), Some("image/gif"));
        assert_eq!(image_mime(b"RIFF0000WEBPxx"), Some("image/webp"));
        assert_eq!(image_mime(b"MZ\x90\x00"), None);
    }
}
