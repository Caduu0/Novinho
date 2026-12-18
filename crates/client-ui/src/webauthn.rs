//! Chaves de segurança pelo Windows (webauthn.dll): o próprio Windows mostra a janela do
//! Windows Hello (PIN, digital, rosto ou senha) e, no Windows 11, a opção "iPhone, iPad ou Android"
//! (QR code + Face ID no celular). O app só pede e entrega o resultado ao servidor.

use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use novinho_proto::PasskeyBegin;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Networking::WindowsWebServices::*;

/// O que a chave devolve ao cadastrar.
pub struct Created {
    pub client_data: Vec<u8>,
    pub attestation_object: Vec<u8>,
}

/// O que a chave devolve ao entrar.
pub struct Asserted {
    pub credential_id: Vec<u8>,
    pub client_data: Vec<u8>,
    pub authenticator_data: Vec<u8>,
    pub signature: Vec<u8>,
}

/// Onde a chave mora.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Where {
    /// Este PC (Windows Hello).
    Pc,
    /// Um celular, por QR code (iPhone com Face ID).
    Phone,
}

const TIMEOUT_MS: u32 = 120_000;

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn unb64(s: &str) -> Result<Vec<u8>, String> {
    B64.decode(s.trim_end_matches('=')).map_err(|_| "dados da chave inválidos".to_string())
}

fn client_data(kind: &str, challenge: &str, rp_id: &str) -> Vec<u8> {
    serde_json::json!({ "type": kind, "challenge": challenge, "origin": format!("https://{rp_id}"), "crossOrigin": false })
        .to_string()
        .into_bytes()
}

fn attachment(w: Where) -> u32 {
    match w {
        Where::Pc => 1,    // WEBAUTHN_AUTHENTICATOR_ATTACHMENT_PLATFORM
        Where::Phone => 2, // WEBAUTHN_AUTHENTICATOR_ATTACHMENT_CROSS_PLATFORM
    }
}

/// Texto simples para os erros mais comuns do Windows.
fn explain(hr: i32) -> String {
    match hr as u32 {
        0x8009_0036 | 0x8023_0001 | 0x8010_006E => "Cancelado.".into(),
        0x8007_05B4 => "O tempo acabou. Tente de novo.".into(),
        0x8009_0011 | 0x8010_0016 => "Nenhuma chave deste aparelho foi encontrada para esta conta.".into(),
        0x8009_000F => "Esta chave já está cadastrada.".into(),
        0x8009_002D => "Este PC não tem Windows Hello (PIN) configurado. Configure em Configurações > Contas > Opções de entrada.".into(),
        0x8007_0057 | 0x8009_0027 => "O Windows recusou o pedido. Atualize o Windows e tente de novo.".into(),
        other => format!("O Windows não conseguiu usar a chave (código {other:#010x})."),
    }
}

/// Segurança do Windows disponível (Windows 10 1903 ou mais novo).
pub fn available() -> bool {
    unsafe { WebAuthNGetApiVersionNumber() >= 1 }
}

fn creds_of(ids: &[Vec<u8>]) -> Vec<WEBAUTHN_CREDENTIAL> {
    ids.iter()
        .map(|id| WEBAUTHN_CREDENTIAL { dwVersion: 1, cbId: id.len() as u32, pbId: id.as_ptr() as *mut u8, pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY })
        .collect()
}

/// Cadastra uma chave nova. Bloqueia até a pessoa responder: rode fora da thread da interface.
pub fn create(hwnd: isize, begin: &PasskeyBegin, label: &str, at: Where) -> Result<Created, String> {
    let rp_id = wide(&begin.rp_id);
    let rp_name = wide("Novinho");
    let rp = WEBAUTHN_RP_ENTITY_INFORMATION { dwVersion: 1, pwszId: rp_id.as_ptr(), pwszName: rp_name.as_ptr(), pwszIcon: null() };
    let mut user_id = unb64(&begin.user_id)?;
    let (user_name, display) = (wide(&begin.user_name), wide(label));
    let user = WEBAUTHN_USER_ENTITY_INFORMATION {
        dwVersion: 1,
        cbId: user_id.len() as u32,
        pbId: user_id.as_mut_ptr(),
        pwszName: user_name.as_ptr(),
        pwszIcon: null(),
        pwszDisplayName: display.as_ptr(),
    };
    // ES256 primeiro e RS256 de reserva: o Windows Hello de alguns PCs (TPM mais antigo) só cria RSA
    let mut algs = [
        WEBAUTHN_COSE_CREDENTIAL_PARAMETER { dwVersion: 1, pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY, lAlg: -7 },
        WEBAUTHN_COSE_CREDENTIAL_PARAMETER { dwVersion: 1, pwszCredentialType: WEBAUTHN_CREDENTIAL_TYPE_PUBLIC_KEY, lAlg: -257 },
    ];
    let params = WEBAUTHN_COSE_CREDENTIAL_PARAMETERS { cCredentialParameters: algs.len() as u32, pCredentialParameters: algs.as_mut_ptr() };
    let mut data = client_data("webauthn.create", &begin.challenge, &begin.rp_id);
    let hash = wide("SHA-256");
    let cd = WEBAUTHN_CLIENT_DATA { dwVersion: 1, cbClientDataJSON: data.len() as u32, pbClientDataJSON: data.as_mut_ptr(), pwszHashAlgId: hash.as_ptr() };
    let exclude: Vec<Vec<u8>> = begin.credentials.iter().filter_map(|c| unb64(c).ok()).collect();
    let mut exclude = creds_of(&exclude);
    let opts = WEBAUTHN_AUTHENTICATOR_MAKE_CREDENTIAL_OPTIONS {
        dwVersion: 1,
        dwTimeoutMilliseconds: TIMEOUT_MS,
        CredentialList: WEBAUTHN_CREDENTIALS { cCredentials: exclude.len() as u32, pCredentials: exclude.as_mut_ptr() },
        dwAuthenticatorAttachment: attachment(at),
        dwUserVerificationRequirement: 1, // exigida: PIN, rosto ou digital
        dwAttestationConveyancePreference: 1, // nenhuma
        ..Default::default()
    };
    let mut out: *mut WEBAUTHN_CREDENTIAL_ATTESTATION = null_mut();
    let hr = unsafe { WebAuthNAuthenticatorMakeCredential(hwnd as *mut core::ffi::c_void, &rp, &user, &params, &cd, &opts, &mut out) };
    if hr < 0 || out.is_null() {
        return Err(explain(hr));
    }
    let r = unsafe {
        let a = &*out;
        if !a.pbAttestationObject.is_null() {
            Ok(std::slice::from_raw_parts(a.pbAttestationObject, a.cbAttestationObject as usize).to_vec())
        } else {
            Err("Este Windows é antigo demais para chaves de segurança. Atualize o Windows.".to_string())
        }
    };
    unsafe { WebAuthNFreeCredentialAttestation(out) };
    Ok(Created { client_data: data, attestation_object: r? })
}

/// Entra com uma das chaves cadastradas. Bloqueia até a pessoa responder.
pub fn get(hwnd: isize, begin: &PasskeyBegin, at: Where) -> Result<Asserted, String> {
    let rp_id = wide(&begin.rp_id);
    let mut data = client_data("webauthn.get", &begin.challenge, &begin.rp_id);
    let hash = wide("SHA-256");
    let cd = WEBAUTHN_CLIENT_DATA { dwVersion: 1, cbClientDataJSON: data.len() as u32, pbClientDataJSON: data.as_mut_ptr(), pwszHashAlgId: hash.as_ptr() };
    let allow: Vec<Vec<u8>> = begin.credentials.iter().filter_map(|c| unb64(c).ok()).collect();
    let mut allow = creds_of(&allow);
    let opts = WEBAUTHN_AUTHENTICATOR_GET_ASSERTION_OPTIONS {
        dwVersion: 1,
        dwTimeoutMilliseconds: TIMEOUT_MS,
        CredentialList: WEBAUTHN_CREDENTIALS { cCredentials: allow.len() as u32, pCredentials: allow.as_mut_ptr() },
        dwAuthenticatorAttachment: attachment(at),
        dwUserVerificationRequirement: 1,
        ..Default::default()
    };
    let mut out: *mut WEBAUTHN_ASSERTION = null_mut();
    let hr = unsafe { WebAuthNAuthenticatorGetAssertion(hwnd as *mut core::ffi::c_void, rp_id.as_ptr(), &cd, &opts, &mut out) };
    if hr < 0 || out.is_null() {
        return Err(explain(hr));
    }
    let r = unsafe {
        let a = &*out;
        let bytes = |p: *mut u8, n: u32| if p.is_null() { Vec::new() } else { std::slice::from_raw_parts(p, n as usize).to_vec() };
        Asserted {
            credential_id: bytes(a.Credential.pbId, a.Credential.cbId),
            client_data: data,
            authenticator_data: bytes(a.pbAuthenticatorData, a.cbAuthenticatorData),
            signature: bytes(a.pbSignature, a.cbSignature),
        }
    };
    unsafe { WebAuthNFreeAssertion(out) };
    Ok(r)
}

pub fn b64(data: &[u8]) -> String {
    B64.encode(data)
}
