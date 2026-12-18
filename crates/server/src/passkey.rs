//! Chaves de segurança (WebAuthn): cadastro e conferência feitos aqui, sem biblioteca de WebAuthn.
//! ES256 (P-256) e RS256 (RSA; o Windows Hello de alguns PCs só cria este), atestado "none". O servidor guarda só a chave pública.
//! O app usa o diálogo do Windows (Windows Hello: PIN/digital/rosto ou senha; iPhone: QR code + Face ID).

use axum::{
    extract::{Path, State},
    http::HeaderMap,
    routing::{delete, get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD as B64, Engine};
use novinho_proto::*;
use p256::ecdsa::{signature::Verifier, Signature, VerifyingKey};
use rand::RngCore;
use rsa::{pkcs1::{DecodeRsaPublicKey, EncodeRsaPublicKey}, pkcs1v15, BigUint, RsaPublicKey};
use sha2::{Digest, Sha256};

use crate::app::{now_ms, AppError, AppResult, AppState};
use crate::audit;
use crate::auth::Auth;
use crate::mfa;

const CHALLENGE_MS: i64 = 5 * 60 * 1000;
const MAX_KEYS: i64 = 8;

pub fn router() -> Router<AppState> {
    Router::new()
        .route("/me/passkeys", get(list))
        .route("/me/passkeys/begin", post(register_begin))
        .route("/me/passkeys/finish", post(register_finish))
        .route("/me/passkeys/{id}", delete(remove))
        .route("/auth/passkey/begin", post(login_begin))
        .route("/auth/passkey/verify", post(login_verify))
}

pub(crate) async fn count(st: &AppState, user: Id) -> AppResult<i64> {
    let (n,): (i64,) = sqlx::query_as("SELECT count(*) FROM passkeys WHERE user_id = $1").bind(user).fetch_one(&st.db).await?;
    Ok(n)
}

/// O "site" da chave: o endereço do servidor, sem porta.
fn rp_id(headers: &HeaderMap) -> String {
    // `NOVINHO_RP_ID` fixa o site da chave (útil quando o proxy não repassa o endereço certo)
    if let Ok(v) = std::env::var("NOVINHO_RP_ID") {
        let v = v.trim().to_ascii_lowercase();
        if !v.is_empty() {
            return v;
        }
    }
    let host = headers.get("host").and_then(|h| h.to_str().ok()).unwrap_or("localhost");
    let host = headers.get("x-forwarded-host").and_then(|h| h.to_str().ok()).unwrap_or(host);
    let host = host.split(',').next().unwrap_or(host).trim();
    // [::1]:8080 | nome:8080
    let name = if let Some(rest) = host.strip_prefix('[') { rest.split(']').next().unwrap_or(rest) } else { host.split(':').next().unwrap_or(host) };
    name.to_ascii_lowercase()
}

fn b64(data: &[u8]) -> String {
    B64.encode(data)
}

fn unb64(s: &str) -> AppResult<Vec<u8>> {
    B64.decode(s.trim_end_matches('=')).map_err(|_| AppError::BadRequest("dados da chave inválidos"))
}

async fn new_challenge(st: &AppState, user: Id, purpose: &str) -> AppResult<Vec<u8>> {
    let mut c = vec![0u8; 32];
    rand::thread_rng().fill_bytes(&mut c);
    let now = now_ms();
    sqlx::query("DELETE FROM passkey_challenges WHERE expires_at <= $1").bind(now).execute(&st.db).await?;
    sqlx::query("INSERT INTO passkey_challenges (challenge, user_id, purpose, expires_at) VALUES ($1,$2,$3,$4)")
        .bind(&c)
        .bind(user)
        .bind(purpose)
        .bind(now + CHALLENGE_MS)
        .execute(&st.db)
        .await?;
    Ok(c)
}

/// Gasta o desafio (uso único). Falha se não existe, venceu ou é de outra pessoa/finalidade.
async fn spend_challenge(st: &AppState, challenge: &[u8], user: Id, purpose: &str) -> AppResult<()> {
    let r = sqlx::query("DELETE FROM passkey_challenges WHERE challenge = $1 AND user_id = $2 AND purpose = $3 AND expires_at > $4")
        .bind(challenge)
        .bind(user)
        .bind(purpose)
        .bind(now_ms())
        .execute(&st.db)
        .await?;
    if r.rows_affected() == 1 {
        Ok(())
    } else {
        Err(AppError::BadRequest("o tempo para usar a chave acabou; tente de novo"))
    }
}

// ---------- CBOR mínimo (só o que o WebAuthn usa) ----------

#[derive(Debug, Clone, PartialEq)]
enum Cbor {
    Int(i64),
    Bytes(Vec<u8>),
    Text(String),
    Array(Vec<Cbor>),
    Map(Vec<(Cbor, Cbor)>),
    Other,
}

fn cbor_read(d: &[u8], pos: &mut usize, depth: u8) -> Option<Cbor> {
    if depth > 8 {
        return None;
    }
    let b = *d.get(*pos)?;
    *pos += 1;
    let (major, info) = (b >> 5, b & 31);
    let len: u64 = match info {
        0..=23 => info as u64,
        24 => {
            let v = *d.get(*pos)? as u64;
            *pos += 1;
            v
        }
        25 => {
            let v = u16::from_be_bytes(d.get(*pos..*pos + 2)?.try_into().ok()?) as u64;
            *pos += 2;
            v
        }
        26 => {
            let v = u32::from_be_bytes(d.get(*pos..*pos + 4)?.try_into().ok()?) as u64;
            *pos += 4;
            v
        }
        27 => {
            let v = u64::from_be_bytes(d.get(*pos..*pos + 8)?.try_into().ok()?);
            *pos += 8;
            v
        }
        _ => return None,
    };
    Some(match major {
        0 => Cbor::Int(i64::try_from(len).ok()?),
        1 => Cbor::Int(-1 - i64::try_from(len).ok()?),
        2 | 3 => {
            let n = usize::try_from(len).ok()?;
            let bytes = d.get(*pos..pos.checked_add(n)?)?.to_vec();
            *pos += n;
            if major == 2 { Cbor::Bytes(bytes) } else { Cbor::Text(String::from_utf8(bytes).ok()?) }
        }
        4 => {
            let n = usize::try_from(len).ok()?.min(64);
            Cbor::Array((0..n).map(|_| cbor_read(d, pos, depth + 1)).collect::<Option<_>>()?)
        }
        5 => {
            let n = usize::try_from(len).ok()?.min(64);
            Cbor::Map((0..n).map(|_| Some((cbor_read(d, pos, depth + 1)?, cbor_read(d, pos, depth + 1)?))).collect::<Option<_>>()?)
        }
        _ => Cbor::Other,
    })
}

fn map_get<'a>(m: &'a [(Cbor, Cbor)], key: &Cbor) -> Option<&'a Cbor> {
    m.iter().find(|(k, _)| k == key).map(|(_, v)| v)
}

/// Dados do cadastro: (id da chave, ponto P-256 sem compressão).
struct Registered {
    cred_id: Vec<u8>,
    public_key: Vec<u8>,
}

fn check_client_data(json: &[u8], kind: &str, challenge: &[u8]) -> AppResult<()> {
    let v: serde_json::Value = serde_json::from_slice(json).map_err(|_| AppError::BadRequest("dados da chave inválidos"))?;
    let ok = v["type"] == kind && v["challenge"].as_str().map(|c| unb64(c).ok().as_deref() == Some(challenge)).unwrap_or(false);
    if ok { Ok(()) } else { Err(AppError::BadRequest("a chave respondeu a outro pedido")) }
}

/// Confere os dados de autenticação: rpIdHash, presença do usuário e verificação (PIN/rosto/digital).
fn check_auth_data(ad: &[u8], rp_id: &str) -> AppResult<u32> {
    if ad.len() < 37 {
        return Err(AppError::BadRequest("dados da chave inválidos"));
    }
    if ad[..32] != Sha256::digest(rp_id.as_bytes())[..] {
        return Err(AppError::BadRequest("a chave é de outro endereço"));
    }
    let flags = ad[32];
    if flags & 0x01 == 0 || flags & 0x04 == 0 {
        return Err(AppError::BadRequest("a chave não confirmou que é você (PIN, rosto ou digital)"));
    }
    Ok(u32::from_be_bytes(ad[33..37].try_into().unwrap()))
}

fn parse_attestation(att: &[u8], rp_id: &str) -> AppResult<Registered> {
    let bad = || AppError::BadRequest("dados da chave inválidos");
    let mut pos = 0;
    let Some(Cbor::Map(m)) = cbor_read(att, &mut pos, 0) else { return Err(bad()) };
    let Some(Cbor::Bytes(ad)) = map_get(&m, &Cbor::Text("authData".into())) else { return Err(bad()) };
    check_auth_data(ad, rp_id)?;
    if ad[32] & 0x40 == 0 || ad.len() < 55 {
        return Err(bad());
    }
    let id_len = u16::from_be_bytes([ad[53], ad[54]]) as usize;
    let cred_id = ad.get(55..55 + id_len).ok_or_else(bad)?.to_vec();
    let mut p = 55 + id_len;
    let Some(Cbor::Map(key)) = cbor_read(ad, &mut p, 0) else { return Err(bad()) };
    let get = |k: i64| map_get(&key, &Cbor::Int(k));
    if cred_id.is_empty() || cred_id.len() > 1024 {
        return Err(bad());
    }
    let public_key = if get(1) == Some(&Cbor::Int(2)) && get(3) == Some(&Cbor::Int(-7)) && get(-1) == Some(&Cbor::Int(1)) {
        // kty 2 (EC), alg -7 (ES256), crv 1 (P-256)
        let (Some(Cbor::Bytes(x)), Some(Cbor::Bytes(y))) = (get(-2), get(-3)) else { return Err(bad()) };
        if x.len() != 32 || y.len() != 32 {
            return Err(bad());
        }
        let mut public_key = vec![0x04];
        public_key.extend_from_slice(x);
        public_key.extend_from_slice(y);
        VerifyingKey::from_sec1_bytes(&public_key).map_err(|_| bad())?;
        public_key
    } else if get(1) == Some(&Cbor::Int(3)) && get(3) == Some(&Cbor::Int(-257)) {
        // kty 3 (RSA), alg -257 (RS256): guardada como PKCS#1 DER (começa com 0x30)
        let (Some(Cbor::Bytes(n)), Some(Cbor::Bytes(e))) = (get(-1), get(-2)) else { return Err(bad()) };
        if n.len() < 128 || n.len() > 1024 || e.is_empty() || e.len() > 8 {
            return Err(bad());
        }
        let key = RsaPublicKey::new(BigUint::from_bytes_be(n), BigUint::from_bytes_be(e)).map_err(|_| bad())?;
        key.to_pkcs1_der().map_err(|_| bad())?.as_bytes().to_vec()
    } else {
        return Err(AppError::BadRequest("só chaves ES256 ou RS256 são aceitas"));
    };
    Ok(Registered { cred_id, public_key })
}

/// Confere a assinatura de um login. Devolve o novo contador.
fn check_assertion(public_key: &[u8], auth_data: &[u8], client_data: &[u8], sig_der: &[u8], rp_id: &str, old_count: i64) -> AppResult<i64> {
    let count = check_auth_data(auth_data, rp_id)?;
    let mut msg = auth_data.to_vec();
    msg.extend_from_slice(&Sha256::digest(client_data));
    if public_key.first() == Some(&0x30) {
        let key = RsaPublicKey::from_pkcs1_der(public_key).map_err(|_| AppError::BadRequest("chave inválida"))?;
        let sig = pkcs1v15::Signature::try_from(sig_der).map_err(|_| AppError::BadRequest("assinatura inválida"))?;
        pkcs1v15::VerifyingKey::<Sha256>::new(key).verify(&msg, &sig).map_err(|_| AppError::BadRequest("a chave não confere"))?;
    } else {
        let key = VerifyingKey::from_sec1_bytes(public_key).map_err(|_| AppError::BadRequest("chave inválida"))?;
        let sig = Signature::from_der(sig_der).map_err(|_| AppError::BadRequest("assinatura inválida"))?;
        key.verify(&msg, &sig).map_err(|_| AppError::BadRequest("a chave não confere"))?;
    }
    // contador que não sobe indica chave clonada (quando a chave usa contador)
    if (count != 0 || old_count != 0) && i64::from(count) <= old_count {
        return Err(AppError::BadRequest("a chave foi recusada (contador repetido)"));
    }
    Ok(i64::from(count))
}

// ---------- rotas ----------

async fn list(State(st): State<AppState>, Auth(u): Auth) -> AppResult<Json<Vec<PasskeyInfo>>> {
    let rows: Vec<(i64, String, String, i64, Option<i64>)> =
        sqlx::query_as("SELECT id, name, kind, created_at, last_used FROM passkeys WHERE user_id = $1 ORDER BY created_at")
            .bind(u.id)
            .fetch_all(&st.db)
            .await?;
    Ok(Json(rows.into_iter().map(|(id, name, kind, created_at, last_used)| PasskeyInfo { id, name, kind, created_at, last_used }).collect()))
}

async fn creds_of(st: &AppState, user: Id) -> AppResult<Vec<String>> {
    let rows: Vec<(Vec<u8>,)> = sqlx::query_as("SELECT cred_id FROM passkeys WHERE user_id = $1").bind(user).fetch_all(&st.db).await?;
    Ok(rows.into_iter().map(|(c,)| b64(&c)).collect())
}

async fn register_begin(State(st): State<AppState>, headers: HeaderMap, Auth(u): Auth) -> AppResult<Json<PasskeyBegin>> {
    if count(&st, u.id).await? >= MAX_KEYS {
        return Err(AppError::Conflict("limite de chaves de segurança atingido; remova uma"));
    }
    let challenge = new_challenge(&st, u.id, "register").await?;
    Ok(Json(PasskeyBegin {
        challenge: b64(&challenge),
        rp_id: rp_id(&headers),
        user_id: b64(&u.id.to_be_bytes()),
        user_name: u.username.clone(),
        credentials: creds_of(&st, u.id).await?,
    }))
}

async fn register_finish(State(st): State<AppState>, headers: HeaderMap, Auth(u): Auth, Json(req): Json<PasskeyFinishReq>) -> AppResult<Json<PasskeyInfo>> {
    let challenge = unb64(&req.challenge)?;
    spend_challenge(&st, &challenge, u.id, "register").await?;
    let client = unb64(&req.client_data_json)?;
    check_client_data(&client, "webauthn.create", &challenge)?;
    let reg = parse_attestation(&unb64(&req.attestation_object)?, &rp_id(&headers))?;
    let name: String = req.name.trim().chars().take(40).collect();
    let name = if name.is_empty() { "Chave de segurança".to_string() } else { name };
    let kind = if req.kind == "phone" { "phone" } else { "pc" };
    let (id, now) = (st.ids.next(), now_ms());
    let r = sqlx::query("INSERT INTO passkeys (id, user_id, cred_id, public_key, name, kind, created_at) VALUES ($1,$2,$3,$4,$5,$6,$7)")
        .bind(id)
        .bind(u.id)
        .bind(&reg.cred_id)
        .bind(&reg.public_key)
        .bind(&name)
        .bind(kind)
        .bind(now)
        .execute(&st.db)
        .await;
    if let Err(sqlx::Error::Database(e)) = &r {
        if e.is_unique_violation() {
            return Err(AppError::Conflict("esta chave já está cadastrada"));
        }
    }
    r?;
    audit::record(&st, Some(&u), "passkey_add", &u.username, &name).await;
    crate::notify::account(&st, u.id, crate::notify::Kind::Security, "Chave de segurança adicionada",
        &format!("A chave \"{name}\" foi cadastrada na sua conta. Se não foi você, troque a senha e fale com um administrador.")).await;
    Ok(Json(PasskeyInfo { id, name, kind: kind.into(), created_at: now, last_used: None }))
}

async fn remove(State(st): State<AppState>, Auth(u): Auth, Path(id): Path<Id>) -> AppResult<Json<Health>> {
    let r: Option<(String,)> = sqlx::query_as("DELETE FROM passkeys WHERE id = $1 AND user_id = $2 RETURNING name").bind(id).bind(u.id).fetch_optional(&st.db).await?;
    let Some((name,)) = r else { return Err(AppError::NotFound) };
    audit::record(&st, Some(&u), "passkey_remove", &u.username, &name).await;
    Ok(Json(Health { status: "ok".into(), version: String::new() }))
}

async fn login_begin(State(st): State<AppState>, headers: HeaderMap, Json(req): Json<MfaTicketReq>) -> AppResult<Json<PasskeyBegin>> {
    let (user, _) = mfa::ticket_user(&st, &req.ticket, "verify").await?;
    mfa::count_attempt(&st, user.id)?;
    let credentials = creds_of(&st, user.id).await?;
    if credentials.is_empty() {
        return Err(AppError::BadRequest("esta conta não tem chave de segurança"));
    }
    let challenge = new_challenge(&st, user.id, "login").await?;
    Ok(Json(PasskeyBegin { challenge: b64(&challenge), rp_id: rp_id(&headers), user_id: String::new(), user_name: user.username, credentials }))
}

async fn login_verify(
    State(st): State<AppState>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<std::net::SocketAddr>,
    headers: HeaderMap,
    Json(req): Json<PasskeyLoginReq>,
) -> AppResult<Json<AuthResp>> {
    let ip = crate::api::client_ip(&headers, peer);
    let (user, remember) = mfa::ticket_user(&st, &req.ticket, "verify").await?;
    mfa::count_attempt(&st, user.id)?;
    let (cred_id, client, auth_data, sig) = (unb64(&req.credential_id)?, unb64(&req.client_data_json)?, unb64(&req.authenticator_data)?, unb64(&req.signature)?);
    let row: Option<(i64, Vec<u8>, i64)> = sqlx::query_as("SELECT id, public_key, sign_count FROM passkeys WHERE cred_id = $1 AND user_id = $2")
        .bind(&cred_id)
        .bind(user.id)
        .fetch_optional(&st.db)
        .await?;
    let fail = |why: &'static str| async {
        audit::record(&st, None, "login_fail", &user.username, why).await;
    };
    let Some((key_id, public_key, old_count)) = row else {
        fail("chave de segurança desconhecida").await;
        return Err(AppError::BadRequest("esta chave não é desta conta"));
    };
    // o desafio vem dentro dos dados do cliente
    let v: serde_json::Value = serde_json::from_slice(&client).map_err(|_| AppError::BadRequest("dados da chave inválidos"))?;
    let challenge = unb64(v["challenge"].as_str().unwrap_or(""))?;
    spend_challenge(&st, &challenge, user.id, "login").await?;
    check_client_data(&client, "webauthn.get", &challenge)?;
    let count = match check_assertion(&public_key, &auth_data, &client, &sig, &rp_id(&headers), old_count) {
        Ok(c) => c,
        Err(e) => {
            fail("chave de segurança recusada").await;
            return Err(e);
        }
    };
    mfa::spend_ticket(&st, &req.ticket).await?;
    st.logins.key_succeeded(&mfa::guard_key(user.id));
    sqlx::query("UPDATE passkeys SET sign_count = $2, last_used = $3 WHERE id = $1").bind(key_id).bind(count).bind(now_ms()).execute(&st.db).await?;
    Ok(Json(mfa::sign_in(&st, user, remember, "com chave de segurança", &ip).await?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::{signature::Signer, SigningKey};

    fn cose(x: &[u8], y: &[u8]) -> Vec<u8> {
        // {1: 2, 3: -7, -1: 1, -2: x, -3: y}
        let mut v = vec![0xa5, 0x01, 0x02, 0x03, 0x26, 0x20, 0x01, 0x21, 0x58, 0x20];
        v.extend_from_slice(x);
        v.extend_from_slice(&[0x22, 0x58, 0x20]);
        v.extend_from_slice(y);
        v
    }

    fn auth_data(rp: &str, flags: u8, count: u32, cred: Option<(&[u8], Vec<u8>)>) -> Vec<u8> {
        let mut d = Sha256::digest(rp.as_bytes()).to_vec();
        d.push(flags);
        d.extend_from_slice(&count.to_be_bytes());
        if let Some((id, key)) = cred {
            d.extend_from_slice(&[0u8; 16]);
            d.extend_from_slice(&(id.len() as u16).to_be_bytes());
            d.extend_from_slice(id);
            d.extend_from_slice(&key);
        }
        d
    }

    fn attestation(ad: &[u8]) -> Vec<u8> {
        // {"fmt": "none", "attStmt": {}, "authData": bytes}
        let mut v = vec![0xa3, 0x63];
        v.extend_from_slice(b"fmt");
        v.extend_from_slice(&[0x64]);
        v.extend_from_slice(b"none");
        v.push(0x67);
        v.extend_from_slice(b"attStmt");
        v.push(0xa0);
        v.push(0x68);
        v.extend_from_slice(b"authData");
        v.extend_from_slice(&[0x59, (ad.len() >> 8) as u8, ad.len() as u8]);
        v.extend_from_slice(ad);
        v
    }

    fn key() -> (SigningKey, Vec<u8>, Vec<u8>) {
        let sk = SigningKey::from_slice(&[7u8; 32]).unwrap();
        let pt = sk.verifying_key().to_encoded_point(false);
        (sk, pt.x().unwrap().to_vec(), pt.y().unwrap().to_vec())
    }

    #[test]
    fn cadastro_le_id_e_chave() {
        let (_, x, y) = key();
        let ad = auth_data("novinho.exemplo", 0x45, 0, Some((&[1, 2, 3], cose(&x, &y))));
        let r = parse_attestation(&attestation(&ad), "novinho.exemplo").unwrap();
        assert_eq!(r.cred_id, vec![1, 2, 3]);
        assert_eq!(&r.public_key[1..33], &x[..]);
    }

    #[test]
    fn cadastro_recusa_outro_endereco_e_sem_verificacao() {
        let (_, x, y) = key();
        let ad = auth_data("novinho.exemplo", 0x45, 0, Some((&[1], cose(&x, &y))));
        assert!(parse_attestation(&attestation(&ad), "outro.site").is_err());
        let sem_uv = auth_data("novinho.exemplo", 0x41, 0, Some((&[1], cose(&x, &y))));
        assert!(parse_attestation(&attestation(&sem_uv), "novinho.exemplo").is_err());
    }

    #[test]
    fn login_confere_assinatura_e_contador() {
        let (sk, x, y) = key();
        let mut pubkey = vec![4];
        pubkey.extend_from_slice(&x);
        pubkey.extend_from_slice(&y);
        let client = br#"{"type":"webauthn.get","challenge":"abc"}"#;
        let ad = auth_data("novinho.exemplo", 0x05, 5, None);
        let mut msg = ad.clone();
        msg.extend_from_slice(&Sha256::digest(client));
        let sig: Signature = sk.sign(&msg);
        let der = sig.to_der();
        assert_eq!(check_assertion(&pubkey, &ad, client, der.as_bytes(), "novinho.exemplo", 4).unwrap(), 5);
        // contador igual ou menor: recusado
        assert!(check_assertion(&pubkey, &ad, client, der.as_bytes(), "novinho.exemplo", 5).is_err());
        // dados trocados: assinatura não confere
        assert!(check_assertion(&pubkey, &ad, b"{}", der.as_bytes(), "novinho.exemplo", 0).is_err());
        // outro endereço
        assert!(check_assertion(&pubkey, &ad, client, der.as_bytes(), "outro.site", 0).is_err());
    }

    #[test]
    fn rsa_cadastro_e_login() {
        use rsa::{pkcs1v15::SigningKey as RsaSigner, traits::PublicKeyParts, RsaPrivateKey};
        let sk = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
        let pk = sk.to_public_key();
        let (n, e) = (pk.n().to_bytes_be(), pk.e().to_bytes_be());
        // {1: 3, 3: -257, -1: n, -2: e}
        let mut cose = vec![0xa4, 0x01, 0x03, 0x03, 0x39, 0x01, 0x00, 0x20, 0x59, 0x01, 0x00];
        cose.extend_from_slice(&n);
        cose.extend_from_slice(&[0x21, 0x43]);
        cose.extend_from_slice(&e);
        let ad = auth_data("novinho.exemplo", 0x45, 0, Some((&[9, 9], cose)));
        let r = parse_attestation(&attestation(&ad), "novinho.exemplo").unwrap();
        assert_eq!(r.public_key[0], 0x30);
        let client = br#"{"type":"webauthn.get","challenge":"abc"}"#;
        let ad = auth_data("novinho.exemplo", 0x05, 1, None);
        let mut msg = ad.clone();
        msg.extend_from_slice(&Sha256::digest(client));
        let sig = rsa::signature::SignatureEncoding::to_vec(&rsa::signature::Signer::sign(&RsaSigner::<Sha256>::new(sk), &msg));
        assert_eq!(check_assertion(&r.public_key, &ad, client, &sig, "novinho.exemplo", 0).unwrap(), 1);
        assert!(check_assertion(&r.public_key, &ad, b"{}", &sig, "novinho.exemplo", 0).is_err());
    }

    #[test]
    fn rp_id_tira_a_porta() {
        let mut h = HeaderMap::new();
        h.insert("host", "Novinho.Exemplo:8443".parse().unwrap());
        assert_eq!(rp_id(&h), "novinho.exemplo");
    }
}
