//! Google service-account authentication: signed JWT (RS256) exchanged for an OAuth2 access token.

use crate::providers::DEFAULT_TOKEN_URI;
use crate::{http, CloudError, Result};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use rsa::pkcs1::DecodeRsaPrivateKey;
use rsa::pkcs1v15::SigningKey;
use rsa::pkcs8::DecodePrivateKey;
use rsa::signature::{SignatureEncoding, Signer};
use rsa::RsaPrivateKey;
use serde_json::{json, Value};
use sha2::Sha256;

/// Build the signed assertion JWT for a service-account JSON document.
pub fn build_jwt(sa: &Value, scope: &str, now_unix: u64) -> Result<String> {
    let email = sa
        .get("client_email")
        .and_then(Value::as_str)
        .ok_or_else(|| CloudError::Other("service-account JSON has no client_email".into()))?;
    let pem = sa
        .get("private_key")
        .and_then(Value::as_str)
        .ok_or_else(|| CloudError::Other("service-account JSON has no private_key".into()))?;
    let aud = token_uri(sa);
    let key = RsaPrivateKey::from_pkcs8_pem(pem)
        .or_else(|_| RsaPrivateKey::from_pkcs1_pem(pem))
        .map_err(|e| CloudError::Other(format!("invalid service-account private key: {e}")))?;

    let header = json!({"alg": "RS256", "typ": "JWT"});
    let claims =
        json!({"iss": email, "scope": scope, "aud": aud, "iat": now_unix, "exp": now_unix + 3600});
    let signing_input = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    let signer = SigningKey::<Sha256>::new(key);
    let sig = signer.sign(signing_input.as_bytes());
    Ok(format!(
        "{signing_input}.{}",
        URL_SAFE_NO_PAD.encode(sig.to_bytes())
    ))
}

pub(crate) fn token_uri(sa: &Value) -> String {
    sa.get("token_uri")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(DEFAULT_TOKEN_URI)
        .to_string()
}

/// Read the service-account file, sign a JWT and exchange it for an access token.
pub fn service_account_token(
    credentials_path: &str,
    scope: &str,
    timeout_secs: u64,
) -> Result<String> {
    let raw = std::fs::read_to_string(credentials_path).map_err(|e| {
        CloudError::Other(format!(
            "cannot read service-account file {credentials_path:?}: {e}"
        ))
    })?;
    let sa: Value = serde_json::from_str(&raw).map_err(|e| {
        CloudError::Other(format!(
            "invalid service-account JSON {credentials_path:?}: {e}"
        ))
    })?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let jwt = build_jwt(&sa, scope, now)?;
    let resp = http::post_form(
        "Google OAuth",
        &token_uri(&sa),
        &[
            ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
            ("assertion", &jwt),
        ],
        timeout_secs,
    )?;
    if resp.is_error() {
        return Err(http::error_from("Google OAuth", resp));
    }
    let v = resp.json().map_err(CloudError::Other)?;
    v.get("access_token")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| CloudError::Other("Google OAuth response has no access_token".into()))
}
