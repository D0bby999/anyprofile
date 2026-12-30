// SPDX-License-Identifier: AGPL-3.0-or-later

//! AnyProfile Pro licensing: Ed25519 JWT certificate verification + pro.anytools.world API client.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use storage_core::secrets::SecretStore;

use crate::dto::{AccountDevice, AccountLicense, DeviceInfo, ProAccountStatus, ProStatus};

pub const PRO_DEFAULT_URL: &str = "https://pro.anytools.world";
pub const PRO_VAULT: &str = "anyprofile-pro";
pub const PRO_ACCOUNT_LICENSE: &str = "license";
pub const PRO_ACCOUNT_CERT: &str = "certificate";
pub const PRO_ACCOUNT_DEVICE: &str = "device-key";
pub const PRO_ACCOUNT_ACCESS: &str = "account-access";
pub const PRO_ACCOUNT_EMAIL: &str = "account-email";
const LEGACY_ACCOUNT_TOKENS: &str = "account-tokens";

const LICENSE_PUBKEY_B64: &str = "uyAErxBEjJ2r0FvaLLs60Zo4qXYSsKeGCdPGlT8pUVA=";
const RUNTIME_PUBKEY_B64: &str = "lmdkGy4IWL7pDEG7AoHf9tEYDRdgGnPILkC6MJGxWvI=";
const CLOCK_SKEW_SECS: i64 = 300;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SignedRuntime {
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub sha256: String,
    #[serde(default)]
    pub size: i64,
    #[serde(default)]
    pub sig: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub source_url: String,
}

pub fn host_platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => "darwin-arm64",
        ("macos", "x86_64") => "darwin-amd64",
        ("windows", "x86_64") => "windows-amd64",
        ("windows", "aarch64") => "windows-arm64",
        ("linux", "aarch64") => "linux-arm64",
        _ => "linux-amd64",
    }
}

pub fn verify_runtime_with_key(r: &SignedRuntime, pubkey_bytes: &[u8]) -> bool {
    if pubkey_bytes.len() != 32
        || r.sha256.len() != 64
        || !r.sha256.bytes().all(|b| b.is_ascii_hexdigit())
        || r.version.is_empty()
        || r.version.contains("..")
        || r.version.contains('/')
        || r.version.contains('\\')
    {
        return false;
    }
    let Ok(sig) = B64_STD.decode(r.sig.trim()) else {
        return false;
    };
    let msg = format!(
        "anyprofile-runtime\n{}\n{}\n{}\n{}",
        r.engine, r.platform, r.version, r.sha256
    );
    UnparsedPublicKey::new(&ED25519, pubkey_bytes)
        .verify(msg.as_bytes(), &sig)
        .is_ok()
}

pub fn verify_runtime(r: &SignedRuntime) -> bool {
    let Ok(pub_bytes) = B64_STD.decode(RUNTIME_PUBKEY_B64) else {
        return false;
    };
    verify_runtime_with_key(r, &pub_bytes)
}

pub async fn fetch_signed_runtimes(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    app_version: &str,
) -> Result<Vec<SignedRuntime>, String> {
    let client = http_client()?;
    let platform = host_platform();
    let payload = if let Ok(raw_key) = secrets.get(PRO_VAULT, PRO_ACCOUNT_LICENSE)
        && let Ok(key) = String::from_utf8(raw_key)
        && !key.trim().is_empty()
    {
        json!({
            "key": key.trim(),
            "install_id": install_id,
            "have": "",
            "app": app_version,
            "platform": platform,
        })
    } else if let Ok(raw_cert) = secrets.get(PRO_VAULT, PRO_ACCOUNT_CERT)
        && let Ok(cert_s) = String::from_utf8(raw_cert)
        && let Ok(cert) = verify_certificate_for_device(cert_s.trim(), None)
        && let Ok(seed) = ensure_device_seed(secrets)
        && let Ok(kp) = Ed25519KeyPair::from_seed_unchecked(&seed)
    {
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let dev_pub = B64_STD.encode(kp.public_key().as_ref());
        let msg = format!("anyprofile-pack\n{}\n{dev_pub}\n{ts}", cert.license_id);
        let sig = B64_STD.encode(kp.sign(msg.as_bytes()).as_ref());
        json!({
            "license_id": cert.license_id,
            "device_pubkey": dev_pub,
            "ts": ts,
            "sig": sig,
            "have": "",
            "app": app_version,
            "platform": platform,
        })
    } else {
        return Err("Pro license is required to fetch Mobile runtime".into());
    };

    let url = format!("{}/v1/pack", pro_base_url());
    let resp = client
        .post(&url)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("cannot reach AnyProfile Pro server: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Pro runtime catalog failed (HTTP {})", resp.status()));
    }
    let body: Value = resp
        .json()
        .await
        .map_err(|e| format!("invalid Pro runtime response: {e}"))?;
    let rts: Vec<SignedRuntime> = body
        .get("runtimes")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .unwrap_or_default();
    Ok(rts.into_iter().filter(verify_runtime).collect())
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CertDevice {
    #[serde(default)]
    pub install_id: String,
    #[serde(default)]
    pub pubkey: String,
}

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
    #[serde(default)]
    pub device: CertDevice,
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

pub fn pro_buy_url(plan: &str) -> String {
    let base = pro_base_url();
    let p = plan.trim();
    if p.is_empty() {
        format!("{base}/buy")
    } else {
        let enc: String = url::form_urlencoded::byte_serialize(p.as_bytes()).collect();
        format!("{base}/buy?plan={enc}")
    }
}

fn ensure_device_seed(secrets: &Arc<dyn SecretStore>) -> Result<Vec<u8>, String> {
    if let Ok(seed) = secrets.get(PRO_VAULT, PRO_ACCOUNT_DEVICE)
        && seed.len() == 32
    {
        return Ok(seed);
    }
    let mut seed = vec![0u8; 32];
    getrandom::getrandom(&mut seed).map_err(|e| e.to_string())?;
    secrets
        .set(PRO_VAULT, PRO_ACCOUNT_DEVICE, &seed)
        .map_err(|e| e.to_string())?;
    Ok(seed)
}

pub fn device_public_key_b64(secrets: &Arc<dyn SecretStore>) -> Option<String> {
    let seed = secrets.get(PRO_VAULT, PRO_ACCOUNT_DEVICE).ok()?;
    if seed.len() != 32 {
        return None;
    }
    let kp = Ed25519KeyPair::from_seed_unchecked(&seed).ok()?;
    Some(B64_STD.encode(kp.public_key().as_ref()))
}

fn device_proof_b64(
    secrets: &Arc<dyn SecretStore>,
    license_id: &str,
    now: i64,
) -> Result<(String, String), String> {
    let seed = ensure_device_seed(secrets)?;
    let kp = Ed25519KeyPair::from_seed_unchecked(&seed)
        .map_err(|_| "invalid device key".to_string())?;
    let pub_b64 = B64_STD.encode(kp.public_key().as_ref());
    let msg = format!("{license_id}\n{pub_b64}\n{now}");
    let sig = kp.sign(msg.as_bytes());
    Ok((pub_b64, B64_STD.encode(sig.as_ref())))
}

pub fn verify_certificate(token: &str) -> Result<Certificate, String> {
    verify_certificate_for_device(token, None)
}

pub fn verify_certificate_for_device(
    token: &str,
    expected_device_pub: Option<&str>,
) -> Result<Certificate, String> {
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
    let cert: Certificate =
        serde_json::from_slice(&body).map_err(|e| format!("Pro certificate payload invalid: {e}"))?;

    let now = chrono::Utc::now().timestamp();
    if !cert.iss.is_empty() && cert.iss != "anyprofile-pro" && !cert.iss.contains("anytools.world")
    {
        return Err("Pro certificate issuer is not accepted".into());
    }
    if !cert.aud.is_empty() && cert.aud != "anyprofile-desktop" && cert.aud != "anyprofile" {
        return Err("Pro certificate audience is not accepted".into());
    }
    if cert.nbf > now + CLOCK_SKEW_SECS || cert.iat > now + CLOCK_SKEW_SECS {
        return Err("Pro certificate is from the future".into());
    }
    if let Some(exp_pub) = expected_device_pub
        && !exp_pub.is_empty()
        && !cert.device.pubkey.is_empty()
        && cert.device.pubkey != exp_pub
    {
        return Err("Pro certificate belongs to another device".into());
    }
    Ok(cert)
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
    let dev_pub = device_public_key_b64(secrets);

    if let Ok(raw) = secrets.get(PRO_VAULT, PRO_ACCOUNT_CERT)
        && let Ok(tok) = String::from_utf8(raw)
        && !tok.trim().is_empty()
    {
        match verify_certificate_for_device(&tok, dev_pub.as_deref()) {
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
                    } else if cert.status == "revoked" {
                        "revoked".into()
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
                    test: cert.kind == "test",
                    ..Default::default()
                };
            }
            Err(e) => {
                return ProStatus {
                    key: mask_key(&key),
                    state: "expired".into(),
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

fn read_account_tokens(secrets: &Arc<dyn SecretStore>) -> AccountTokens {
    if let Ok(b) = secrets.get(PRO_VAULT, PRO_ACCOUNT_ACCESS)
        && let Ok(t) = serde_json::from_slice::<AccountTokens>(&b)
        && !t.access_token.is_empty()
    {
        return t;
    }
    if let Ok(b) = secrets.get(PRO_VAULT, LEGACY_ACCOUNT_TOKENS)
        && let Ok(t) = serde_json::from_slice::<AccountTokens>(&b)
        && !t.access_token.is_empty()
    {
        return t;
    }
    AccountTokens::default()
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())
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
    let _ = ensure_device_seed(secrets);
    let dev_pub = device_public_key_b64(secrets).unwrap_or_default();
    let client = http_client()?;
    let url = format!("{}/v1/license/activate", pro_base_url());
    let resp = client
        .post(&url)
        .json(&json!({
            "key": trimmed,
            "install_id": install_id,
            "device_pubkey": dev_pub,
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
        verify_certificate_for_device(cert, Some(&dev_pub))?;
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
    let _ = ensure_device_seed(secrets);
    let dev_pub = device_public_key_b64(secrets).unwrap_or_default();
    let client = http_client()?;
    let url = format!("{}/v1/gift/redeem", pro_base_url());
    let resp = client
        .post(&url)
        .json(&json!({
            "code": trimmed,
            "install_id": install_id,
            "device_pubkey": dev_pub,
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
        verify_certificate_for_device(cert, Some(&dev_pub))?;
        secrets
            .set(PRO_VAULT, PRO_ACCOUNT_CERT, cert.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(read_status(secrets))
}

pub async fn deactivate(secrets: &Arc<dyn SecretStore>, install_id: &str) -> Result<(), String> {
    if let Ok(raw_key) = secrets.get(PRO_VAULT, PRO_ACCOUNT_LICENSE)
        && let Ok(key) = String::from_utf8(raw_key)
        && !key.trim().is_empty()
        && !install_id.is_empty()
        && let Ok(client) = http_client()
    {
        // Best-effort server slot release so deactivating frees the device seat.
        let _ = client
            .post(format!("{}/v1/license/deactivate", pro_base_url()))
            .json(&json!({ "key": key.trim(), "install_id": install_id }))
            .send()
            .await;
    }
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_LICENSE);
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_CERT);
    Ok(())
}

pub async fn license_devices(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
) -> Result<Vec<DeviceInfo>, String> {
    let cert_raw = secrets
        .get(PRO_VAULT, PRO_ACCOUNT_CERT)
        .map_err(|_| "no active Pro certificate".to_string())?;
    let cert = verify_certificate(&String::from_utf8_lossy(&cert_raw))?;
    let now = chrono::Utc::now().timestamp();
    let (pub_b64, proof) = device_proof_b64(secrets, &cert.license_id, now)?;
    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/license/devices", pro_base_url()))
        .json(&json!({
            "license_id": cert.license_id,
            "install_id": install_id,
            "device_pubkey": pub_b64,
            "timestamp": now,
            "proof": proof,
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Pro devices request failed ({})", resp.status()));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    let list = body
        .get("devices")
        .cloned()
        .unwrap_or_else(|| body.clone());
    serde_json::from_value::<Vec<DeviceInfo>>(list).map_err(|e| e.to_string())
}

pub async fn remove_license_device(
    secrets: &Arc<dyn SecretStore>,
    current_install_id: &str,
    target_install_id: &str,
) -> Result<(), String> {
    if target_install_id.trim().is_empty() {
        return Err("install_id is required".into());
    }
    let cert_raw = secrets
        .get(PRO_VAULT, PRO_ACCOUNT_CERT)
        .map_err(|_| "no active Pro certificate".to_string())?;
    let cert = verify_certificate(&String::from_utf8_lossy(&cert_raw))?;
    let now = chrono::Utc::now().timestamp();
    let (pub_b64, proof) = device_proof_b64(secrets, &cert.license_id, now)?;
    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/license/devices/remove", pro_base_url()))
        .json(&json!({
            "license_id": cert.license_id,
            "install_id": current_install_id,
            "target_install_id": target_install_id.trim(),
            "device_pubkey": pub_b64,
            "timestamp": now,
            "proof": proof,
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("remove device failed ({})", resp.status()));
    }
    Ok(())
}

pub async fn account_status(secrets: &Arc<dyn SecretStore>) -> ProAccountStatus {
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return ProAccountStatus::default();
    }
    let Ok(client) = http_client() else {
        return ProAccountStatus::default();
    };
    let url = format!("{}/v1/account/me", pro_base_url());
    match client
        .get(&url)
        .bearer_auth(&tokens.access_token)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(v) = resp.json::<Value>().await {
                let license = v
                    .get("license")
                    .and_then(|l| serde_json::from_value::<AccountLicense>(l.clone()).ok());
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
                    license,
                    error: String::new(),
                };
            }
            ProAccountStatus::default()
        }
        Ok(resp) => ProAccountStatus {
            signed_in: false,
            error: format!("account status HTTP {}", resp.status()),
            ..Default::default()
        },
        Err(e) => ProAccountStatus {
            signed_in: false,
            error: e.to_string(),
            ..Default::default()
        },
    }
}

pub async fn account_link(
    secrets: &Arc<dyn SecretStore>,
    key: &str,
) -> Result<ProAccountStatus, String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("license key is required".into());
    }
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return Err("sign in to your AnyProfile account first".into());
    }
    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/account/link", pro_base_url()))
        .bearer_auth(&tokens.access_token)
        .json(&json!({ "key": trimmed }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("account link failed: {body}"));
    }
    Ok(account_status(secrets).await)
}

pub async fn account_devices(secrets: &Arc<dyn SecretStore>) -> Result<Vec<AccountDevice>, String> {
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return Ok(Vec::new());
    }
    let client = http_client()?;
    let resp = client
        .get(format!("{}/v1/account/devices", pro_base_url()))
        .bearer_auth(&tokens.access_token)
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("account devices failed ({})", resp.status()));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    let list = body
        .get("devices")
        .cloned()
        .unwrap_or_else(|| body.clone());
    serde_json::from_value::<Vec<AccountDevice>>(list).map_err(|e| e.to_string())
}

pub async fn account_remove_device(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
) -> Result<(), String> {
    if install_id.trim().is_empty() {
        return Err("install_id is required".into());
    }
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return Err("sign in to your AnyProfile account first".into());
    }
    let client = http_client()?;
    let resp = client
        .delete(format!(
            "{}/v1/account/devices/{}",
            pro_base_url(),
            url::form_urlencoded::byte_serialize(install_id.trim().as_bytes())
                .collect::<String>()
        ))
        .bearer_auth(&tokens.access_token)
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("remove account device failed ({})", resp.status()));
    }
    Ok(())
}

pub async fn account_activate(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    app_version: &str,
) -> Result<ProStatus, String> {
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return Err("sign in to your AnyProfile account first".into());
    }
    let _ = ensure_device_seed(secrets);
    let dev_pub = device_public_key_b64(secrets).unwrap_or_default();
    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/account/activate", pro_base_url()))
        .bearer_auth(&tokens.access_token)
        .json(&json!({
            "install_id": install_id,
            "device_pubkey": dev_pub,
            "app": app_version,
            "platform": std::env::consts::OS,
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    if !resp.status().is_success() {
        let body = resp.text().await.unwrap_or_default();
        return Err(format!("account activate failed: {body}"));
    }
    let body: Value = resp.json().await.map_err(|e| e.to_string())?;
    if let Some(key) = body.get("key").and_then(Value::as_str) {
        let _ = secrets.set(PRO_VAULT, PRO_ACCOUNT_LICENSE, key.as_bytes());
    }
    if let Some(cert) = body.get("certificate").and_then(Value::as_str) {
        verify_certificate_for_device(cert, Some(&dev_pub))?;
        secrets
            .set(PRO_VAULT, PRO_ACCOUNT_CERT, cert.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(read_status(secrets))
}

pub fn sign_out_account(secrets: &Arc<dyn SecretStore>) {
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_ACCESS);
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_EMAIL);
    let _ = secrets.delete(PRO_VAULT, LEGACY_ACCOUNT_TOKENS);
}

/// Refreshes the stored Pro license certificate against the server when a key or account token is present.
/// Falls back to cached local certificate status when offline or when no credentials are stored.
pub async fn refresh_certificate(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    app_version: &str,
) -> ProStatus {
    if let Ok(raw_key) = secrets.get(PRO_VAULT, PRO_ACCOUNT_LICENSE)
        && let Ok(key) = String::from_utf8(raw_key)
        && !key.trim().is_empty()
        && let Ok(st) = activate_key(secrets, install_id, key.trim(), app_version).await
    {
        return st;
    }
    if !read_account_tokens(secrets).access_token.is_empty()
        && let Ok(st) = account_activate(secrets, install_id, app_version).await
    {
        return st;
    }
    read_status(secrets)
}

/// Runs a localhost OAuth callback listener for Pro account sign-in, saves the received
/// access/refresh tokens into `PRO_VAULT / PRO_ACCOUNT_ACCESS`, and returns the live account status.
pub async fn account_login_oauth<F>(
    secrets: &Arc<dyn SecretStore>,
    open_browser: F,
) -> Result<ProAccountStatus, String>
where
    F: FnOnce(&str) -> Result<(), String>,
{
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let ln = TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("bind OAuth callback: {e}"))?;
    let port = ln.local_addr().map_err(|e| e.to_string())?.port();
    let mut state_bytes = [0u8; 16];
    getrandom::getrandom(&mut state_bytes).map_err(|e| e.to_string())?;
    let expected_state = hex::encode(state_bytes);

    let redirect_uri = format!("http://127.0.0.1:{port}/callback");
    let enc_redir: String = url::form_urlencoded::byte_serialize(redirect_uri.as_bytes()).collect();
    let login_url = format!(
        "{}/login?redirect_uri={enc_redir}&state={expected_state}",
        pro_base_url()
    );
    open_browser(&login_url)?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(180);
    let (got_state, mut access_token, mut refresh_token, code) = loop {
        let rem = deadline
            .checked_duration_since(tokio::time::Instant::now())
            .ok_or_else(|| "sign-in timed out waiting for browser callback".to_string())?;
        let (mut stream, _) = tokio::time::timeout(rem, ln.accept())
            .await
            .map_err(|_| "sign-in timed out waiting for browser callback".to_string())?
            .map_err(|e| format!("OAuth callback accept: {e}"))?;

        let mut buf = vec![0u8; 8192];
        let n = match stream.read(&mut buf).await {
            Ok(n) if n > 0 => n,
            _ => continue,
        };
        let req_line = String::from_utf8_lossy(&buf[..n])
            .lines()
            .next()
            .unwrap_or_default()
            .to_string();
        let target = req_line.split_whitespace().nth(1).unwrap_or_default();
        let full = format!("http://127.0.0.1{target}");
        let Ok(parsed) = url::Url::parse(&full) else {
            continue;
        };
        // Ignore browser auxiliary requests such as /favicon.ico.
        if parsed.path() != "/callback" {
            let _ = stream
                .write_all(b"HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\n")
                .await;
            continue;
        }
        let mut got_state = String::new();
        let mut access_token = String::new();
        let mut refresh_token = String::new();
        let mut code = String::new();
        for (k, v) in parsed.query_pairs() {
            match k.as_ref() {
                "state" => got_state = v.into_owned(),
                "access_token" => access_token = v.into_owned(),
                "refresh_token" => refresh_token = v.into_owned(),
                "code" => code = v.into_owned(),
                _ => {}
            }
        }
        let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<html><body><h3>AnyProfile sign-in received. You may close this tab.</h3></body></html>";
        let _ = stream.write_all(html.as_bytes()).await;
        break (got_state, access_token, refresh_token, code);
    };

    if got_state != expected_state {
        return Err("OAuth state mismatch; please try signing in again".into());
    }

    if access_token.is_empty() && !code.is_empty() {
        let client = http_client()?;
        let resp = client
            .post(format!("{}/v1/account/exchange", pro_base_url()))
            .json(&json!({ "code": code, "redirect_uri": redirect_uri }))
            .send()
            .await
            .map_err(|e| format!("exchange sign-in code: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("account sign-in exchange failed ({})", resp.status()));
        }
        let body: Value = resp.json().await.map_err(|e| e.to_string())?;
        access_token = body
            .get("access_token")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        refresh_token = body
            .get("refresh_token")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
    }
    if access_token.is_empty() {
        return Err("sign-in callback did not include an access token".into());
    }

    let tokens = AccountTokens {
        access_token,
        refresh_token,
        access_expires_at: 0,
        refresh_expires_at: 0,
    };
    let raw = serde_json::to_vec(&tokens).map_err(|e| e.to_string())?;
    secrets
        .set(PRO_VAULT, PRO_ACCOUNT_ACCESS, &raw)
        .map_err(|e| e.to_string())?;
    Ok(account_status(secrets).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verify_runtime_accepts_valid_ed25519_and_rejects_tamper() {
        let seed = [7u8; 32];
        let kp = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let sha = "a".repeat(64);
        let msg = format!("anyprofile-runtime\nanymobile-avo\ndarwin-arm64\n2.0.1\n{sha}");
        let sig = B64_STD.encode(kp.sign(msg.as_bytes()).as_ref());
        let good = SignedRuntime {
            engine: "anymobile-avo".into(),
            version: "2.0.1".into(),
            platform: "darwin-arm64".into(),
            sha256: sha,
            sig,
            url: "https://example.invalid/avo.zip".into(),
            ..Default::default()
        };
        assert!(verify_runtime_with_key(&good, kp.public_key().as_ref()));

        let mut bad = good.clone();
        bad.version = "2.0.2".into();
        assert!(!verify_runtime_with_key(&bad, kp.public_key().as_ref()));

        let mut traversal = good.clone();
        traversal.version = "../evil".into();
        assert!(!verify_runtime_with_key(&traversal, kp.public_key().as_ref()));
    }
}
