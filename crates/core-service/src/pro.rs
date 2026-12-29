// SPDX-License-Identifier: AGPL-3.0-or-later

//! AnyProfile Pro licensing: Ed25519 JWT certificate verification + pro.anytools.world API client.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use storage_core::secrets::SecretStore;

use crate::dto::{ProAccountStatus, ProStatus};

pub const PRO_DEFAULT_URL: &str = "https://pro.anytools.world";
pub const PRO_VAULT: &str = "anyprofile-pro";
pub const PRO_ACCOUNT_LICENSE: &str = "license";
pub const PRO_ACCOUNT_CERT: &str = "certificate";
pub const PRO_ACCOUNT_DEVICE: &str = "device-key";
pub const PRO_ACCOUNT_TOKENS: &str = "account-tokens";

const LICENSE_PUBKEY_B64: &str = "uyAErxBEjJ2r0FvaLLs60Zo4qXYSsKeGCdPGlT8pUVA=";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Certificate {
    #[serde(default)]
    pub iss: String,
    #[serde(default)]
    pub aud: String,
    #[serde(default)]
    pub sub: String,
    #[serde(default)]
    pub jti: String,
    #[serde(default)]
    pub iat: i64,
    #[serde(default)]
    pub nbf: i64,
    #[serde(default)]
    pub exp: i64,
    #[serde(default)]
    pub license_id: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub max_devices: i32,
    #[serde(default)]
    pub paid_through: i64,
    #[serde(default)]
    pub license_expires_at: i64,
    #[serde(default)]
    pub grace_until: i64,
    #[serde(default)]
    pub updates_through: i64,
    #[serde(default)]
    pub refresh_after: i64,
}

impl Certificate {
    pub fn allowed(&self, now_unix: i64) -> bool {
        if self.status == "revoked" || self.status == "pending" {
            return false;
        }
        if self.kind == "lifetime" && self.grace_until == 0 {
            return true;
        }
        self.grace_until > 0 && now_unix <= self.grace_until
    }

    pub fn offline(&self, now_unix: i64) -> bool {
        self.exp > 0 && now_unix > self.exp && self.allowed(now_unix)
    }
}

#[derive(Debug, Deserialize)]
struct JwtHeader {
    alg: String,
    typ: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountTokens {
    #[serde(default)]
    pub access_token: String,
    #[serde(default)]
    pub refresh_token: String,
    #[serde(default)]
    pub access_expires_at: i64,
    #[serde(default)]
    pub refresh_expires_at: i64,
}

pub fn pro_base_url() -> String {
    std::env::var("ANYPROFILE_PRO_URL")
        .ok()
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| PRO_DEFAULT_URL.to_string())
}

pub fn verify_certificate(token: &str) -> Result<Certificate, String> {
    let parts: Vec<&str> = token.trim().split('.').collect();
    if parts.len() != 3 {
        return Err("Pro certificate is not a signed JWT".into());
    }
    let head = B64_URL
        .decode(parts[0])
        .map_err(|_| "Pro certificate header is not base64url".to_string())?;
    let body = B64_URL
        .decode(parts[1])
        .map_err(|_| "Pro certificate payload is not base64url".to_string())?;
    let sig = B64_URL
        .decode(parts[2])
        .map_err(|_| "Pro certificate signature is not base64url".to_string())?;
    let hdr: JwtHeader =
        serde_json::from_slice(&head).map_err(|_| "Pro certificate header invalid".to_string())?;
    if hdr.alg != "EdDSA" || hdr.typ != "anyprofile-license+jwt" {
        return Err("Pro certificate algorithm or type not accepted".into());
    }
    let pub_bytes = B64_STD
        .decode(LICENSE_PUBKEY_B64)
        .map_err(|_| "built-in license key invalid".to_string())?;
    let signing_input = format!("{}.{}", parts[0], parts[1]);
    UnparsedPublicKey::new(&ED25519, &pub_bytes)
        .verify(signing_input.as_bytes(), &sig)
        .map_err(|_| "Pro certificate signature invalid".to_string())?;
    serde_json::from_slice(&body).map_err(|e| format!("Pro certificate payload invalid: {e}"))
}

fn format_unix(ts: i64) -> String {
    if ts <= 0 {
        return String::new();
    }
    chrono::DateTime::<chrono::Utc>::from_timestamp(ts, 0)
        .map(|dt| dt.to_rfc3339())
        .unwrap_or_default()
}

pub fn read_status(secrets: &Arc<dyn SecretStore>) -> ProStatus {
    let key = secrets
        .get(PRO_VAULT, PRO_ACCOUNT_LICENSE)
        .ok()
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default();
    let now = chrono::Utc::now().timestamp();

    if let Ok(raw) = secrets.get(PRO_VAULT, PRO_ACCOUNT_CERT)
        && let Ok(tok) = String::from_utf8(raw)
        && !tok.trim().is_empty()
    {
        match verify_certificate(&tok) {
            Ok(cert) => {
                let active = cert.allowed(now);
                return ProStatus {
                    active,
                    key: mask_key(&key),
                    state: if active {
                        if cert.status.is_empty() {
                            "active".into()
                        } else {
                            cert.status.clone()
                        }
                    } else {
                        "expired".into()
                    },
                    kind: cert.kind.clone(),
                    source: cert.source.clone(),
                    features: cert.features.clone(),
                    paid_through: format_unix(cert.paid_through),
                    license_expires_at: format_unix(cert.license_expires_at),
                    grace_until: format_unix(cert.grace_until),
                    updates_through: format_unix(cert.updates_through),
                    checked_at: format_unix(cert.iat),
                    offline: cert.offline(now),
                    ..Default::default()
                };
            }
            Err(e) => {
                return ProStatus {
                    key: mask_key(&key),
                    error: e,
                    ..Default::default()
                };
            }
        }
    }

    ProStatus {
        key: mask_key(&key),
        ..Default::default()
    }
}

fn mask_key(k: &str) -> String {
    let trimmed = k.trim();
    if trimmed.len() <= 8 {
        return trimmed.to_string();
    }
    format!("{}…{}", &trimmed[..4], &trimmed[trimmed.len() - 4..])
}

pub async fn activate_key(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    key: &str,
    app_version: &str,
) -> Result<ProStatus, String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("license key is empty".into());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("{}/v1/license/activate", pro_base_url());
    let resp = client
        .post(&url)
        .json(&json!({
            "key": trimmed,
            "install_id": install_id,
            "app": app_version,
            "platform": std::env::consts::OS,
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach AnyProfile Pro server: {e}"))?;
    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("invalid Pro server response: {e}"))?;
    if !status.is_success() {
        let msg = body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("Pro activation failed");
        return Err(msg.to_string());
    }
    secrets
        .set(PRO_VAULT, PRO_ACCOUNT_LICENSE, trimmed.as_bytes())
        .map_err(|e| e.to_string())?;
    if let Some(cert) = body.get("certificate").and_then(Value::as_str) {
        verify_certificate(cert)?;
        secrets
            .set(PRO_VAULT, PRO_ACCOUNT_CERT, cert.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(read_status(secrets))
}

pub async fn redeem_gift(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    code: &str,
    app_version: &str,
) -> Result<ProStatus, String> {
    let trimmed = code.trim();
    if trimmed.is_empty() {
        return Err("gift code is empty".into());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let url = format!("{}/v1/gift/redeem", pro_base_url());
    let resp = client
        .post(&url)
        .json(&json!({
            "code": trimmed,
            "install_id": install_id,
            "app": app_version,
            "platform": std::env::consts::OS,
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach AnyProfile Pro server: {e}"))?;
    let status = resp.status();
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("invalid Pro server response: {e}"))?;
    if !status.is_success() {
        let msg = body
            .get("error")
            .and_then(Value::as_str)
            .unwrap_or("gift redemption failed");
        return Err(msg.to_string());
    }
    if let Some(key) = body.get("key").and_then(Value::as_str) {
        let _ = secrets.set(PRO_VAULT, PRO_ACCOUNT_LICENSE, key.as_bytes());
    }
    if let Some(cert) = body.get("certificate").and_then(Value::as_str) {
        verify_certificate(cert)?;
        secrets
            .set(PRO_VAULT, PRO_ACCOUNT_CERT, cert.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(read_status(secrets))
}

pub fn deactivate(secrets: &Arc<dyn SecretStore>) -> Result<(), String> {
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_LICENSE);
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_CERT);
    Ok(())
}

pub async fn account_status(secrets: &Arc<dyn SecretStore>) -> ProAccountStatus {
    let tokens: AccountTokens = secrets
        .get(PRO_VAULT, PRO_ACCOUNT_TOKENS)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    if tokens.access_token.is_empty() {
        return ProAccountStatus::default();
    }
    let Ok(client) = reqwest::Client::builder()
        .timeout(Duration::from_secs(10))
        .build()
    else {
        return ProAccountStatus::default();
    };
    let url = format!("{}/v1/account/me", pro_base_url());
    if let Ok(resp) = client
        .get(&url)
        .bearer_auth(&tokens.access_token)
        .send()
        .await
        && resp.status().is_success()
        && let Ok(v) = resp.json::<Value>().await
    {
        return ProAccountStatus {
            signed_in: v.get("signed_in").and_then(Value::as_bool).unwrap_or(true),
            email: v
                .get("email")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            name: v
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            ..Default::default()
        };
    }
    ProAccountStatus::default()
}

pub fn sign_out_account(secrets: &Arc<dyn SecretStore>) {
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_TOKENS);
}
