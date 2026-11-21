//! Proteção de segredos em disco com DPAPI do Windows: só a mesma conta de usuário, neste PC,
//! consegue abrir. Quem copiar o `session.json` para outro lugar não leva o login junto.
use std::ptr::{null, null_mut};

use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPT_INTEGER_BLOB},
};

/// "Sal" fixo do app: outro programa do mesmo usuário não abre estes dados sem saber isto.
const ENTROPY: &[u8] = b"Novinho.session.v1";

fn blob(d: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_ptr() as *mut u8 }
}

fn take(out: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    let v = unsafe { std::slice::from_raw_parts(out.pbData, out.cbData as usize) }.to_vec();
    unsafe { LocalFree(out.pbData.cast()) };
    v
}

/// Criptografa para a conta atual. `None` se o Windows recusar.
pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
    let (input, ent) = (blob(data), blob(ENTROPY));
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let ok = unsafe { CryptProtectData(&input, null(), &ent, null(), null(), 0, &mut out) };
    (ok != 0).then(|| take(out))
}

/// Descriptografa. `None` se for de outra conta/PC ou se foi adulterado.
pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
    let (input, ent) = (blob(data), blob(ENTROPY));
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    let ok = unsafe { CryptUnprotectData(&input, null_mut(), &ent, null(), null(), 0, &mut out) };
    (ok != 0).then(|| take(out))
}

pub fn to_hex(d: &[u8]) -> String {
    d.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn from_hex(s: &str) -> Option<Vec<u8>> {
    if s.len() % 2 != 0 || !s.is_ascii() {
        return None;
    }
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_not_plaintext() {
        let secret = b"token-super-secreto-123";
        let enc = protect(secret).expect("proteger");
        assert!(!enc.windows(secret.len()).any(|w| w == secret), "não pode conter o texto puro");
        assert_eq!(unprotect(&enc).unwrap(), secret);
    }

    #[test]
    fn tampered_data_is_rejected() {
        let mut enc = protect(b"abc").unwrap();
        let i = enc.len() / 2;
        enc[i] ^= 0xFF;
        assert!(unprotect(&enc).is_none());
        assert!(unprotect(b"lixo qualquer").is_none());
    }

    #[test]
    fn hex_roundtrip() {
        assert_eq!(from_hex(&to_hex(&[0, 1, 254, 255])).unwrap(), [0, 1, 254, 255]);
        assert!(from_hex("abc").is_none());
        assert!(from_hex("zz").is_none());
    }
}
