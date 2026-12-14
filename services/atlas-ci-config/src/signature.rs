//! Deliberately narrow RFC 9421 profile emitted by Woodpecker v3.18.0:
//! httpsign v0.5.2, @request-target + content-digest, created + alg=ed25519.
//! Unsupported profiles fail closed; this is not a general Structured Fields parser.
use axum::http::{HeaderMap, Method, Uri};
use base64::{engine::general_purpose::STANDARD, Engine};
use ring::signature::{UnparsedPublicKey, ED25519};
use sha2::{Digest, Sha256};

pub const LABEL: &str = "woodpecker-ci-extensions";
pub const PATH: &str = "/ciconfig";
pub const MAX_AGE_SECONDS: i64 = 30;
const FUTURE_SKEW_SECONDS: i64 = 2;
const COMPONENTS: &str = "(\"@request-target\" \"content-digest\")";

pub fn public_key(pem: &str) -> anyhow::Result<[u8; 32]> {
    let data = pem
        .trim()
        .strip_prefix("-----BEGIN PUBLIC KEY-----")
        .and_then(|s| s.strip_suffix("-----END PUBLIC KEY-----"))
        .ok_or_else(|| anyhow::anyhow!("Expected an Ed25519 PUBLIC KEY PEM"))?;
    let der = STANDARD
        .decode(data.split_ascii_whitespace().collect::<String>())
        .map_err(|_| anyhow::anyhow!("Invalid public key encoding"))?;
    // RFC 8410 SubjectPublicKeyInfo: OID 1.3.101.112, no parameters, 32 raw bytes.
    const PREFIX: &[u8] = &[
        0x30, 0x2a, 0x30, 0x05, 0x06, 0x03, 0x2b, 0x65, 0x70, 0x03, 0x21, 0x00,
    ];
    anyhow::ensure!(
        der.len() == 44 && der.starts_with(PREFIX),
        "Expected Ed25519 SPKI"
    );
    Ok(der[12..].try_into()?)
}

fn single<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    let mut values = headers.get_all(name).iter();
    let value = values.next()?.to_str().ok()?;
    if values.next().is_some() {
        return None;
    }
    Some(value)
}

/// No signature bytes, body, headers or verification details escape to callers/logs.
pub fn verify(
    key: &[u8; 32],
    method: &Method,
    uri: &Uri,
    headers: &HeaderMap,
    body: &[u8],
    now: i64,
) -> bool {
    if method != Method::POST
        || uri.path_and_query().map(|p| p.as_str()) != Some(PATH)
        || headers.contains_key("content-encoding")
        || headers.contains_key("trailer")
    {
        return false;
    }
    let Some(input) = single(headers, "signature-input") else {
        return false;
    };
    let Some(params) = input.strip_prefix(&format!("{LABEL}=")) else {
        return false;
    };
    let Some(created) = params
        .strip_prefix(&format!("{COMPONENTS};created="))
        .and_then(|s| s.strip_suffix(";alg=\"ed25519\""))
    else {
        return false;
    };
    let Ok(timestamp) = created.parse::<i64>() else {
        return false;
    };
    if timestamp.to_string() != created
        || timestamp < 0
        || timestamp > now.saturating_add(FUTURE_SKEW_SECONDS)
        || timestamp <= now.saturating_sub(MAX_AGE_SECONDS)
    {
        return false;
    }
    let Some(digest) = single(headers, "content-digest") else {
        return false;
    };
    let expected = format!("sha-256=:{}:", STANDARD.encode(Sha256::digest(body)));
    if digest != expected {
        return false;
    }
    let Some(encoded) = single(headers, "signature")
        .and_then(|s| s.strip_prefix(&format!("{LABEL}=:")))
        .and_then(|s| s.strip_suffix(':'))
    else {
        return false;
    };
    let Ok(signature) = STANDARD.decode(encoded) else {
        return false;
    };
    let base = format!("\"@request-target\": {PATH}\n\"content-digest\": {digest}\n\"@signature-params\": {params}");
    UnparsedPublicKey::new(&ED25519, key)
        .verify(base.as_bytes(), &signature)
        .is_ok()
}
