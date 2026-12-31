// SPDX-License-Identifier: AGPL-3.0-or-later

//! AnyProfile Pro licensing: Ed25519 JWT certificate verification + pro.anytools.world API client.

use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::{STANDARD as B64_STD, URL_SAFE_NO_PAD as B64_URL};
use ring::signature::{ED25519, Ed25519KeyPair, KeyPair, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use storage_core::secrets::SecretStore;

use crate::dto::{
    AccountDevice, AccountLicense, DeviceInfo, FeedbackInput, FeedbackReceipt, ProAccountStatus,
    ProStatus,
};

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
    {
        let ts = chrono::Utc::now().timestamp();
        let (dev_pub, sig) = device_proof_b64(secrets, &cert.license_id, ts)?;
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

#[cfg(test)]
static TEST_BASE_URL: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

pub fn pro_base_url() -> String {
    #[cfg(test)]
    if let Ok(g) = TEST_BASE_URL.lock()
        && let Some(u) = g.as_ref()
    {
        return u.clone();
    }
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

fn extract_cert(body: &Value) -> Option<&str> {
    body.get("cert")
        .or_else(|| body.get("certificate"))
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
}

fn server_error_msg(status: reqwest::StatusCode, raw: &str, fallback: &str) -> String {
    let code = serde_json::from_str::<Value>(raw)
        .ok()
        .and_then(|v| v.get("error").and_then(Value::as_str).map(str::to_string))
        .unwrap_or_default();
    match code.as_str() {
        "bad_key" => "this key is not right".into(),
        "revoked" => "this key was revoked (refund or dispute)".into(),
        "too_many_devices" => "this key is in use on 3 computers already".into(),
        "gift_invalid" | "gift_used" | "gift_expired" | "gift_revoked" => {
            "this gift code cannot be used".into()
        }
        "bad_device" => "this computer's Pro device key is not recognised".into(),
        "bad_install_id" => "this computer's Pro install id is not valid".into(),
        "slow_down" => "the Pro server asks to wait a moment".into(),
        "" => format!("{fallback} (HTTP {status})"),
        other => other.to_string(),
    }
}

fn save_account_tokens(secrets: &Arc<dyn SecretStore>, tokens: &AccountTokens) -> Result<(), String> {
    let raw = serde_json::to_vec(tokens).map_err(|e| e.to_string())?;
    secrets
        .set(PRO_VAULT, PRO_ACCOUNT_ACCESS, &raw)
        .map_err(|e| e.to_string())
}

fn parse_account_status(v: &Value) -> ProAccountStatus {
    let license = v
        .get("license")
        .and_then(|l| serde_json::from_value::<AccountLicense>(l.clone()).ok());
    ProAccountStatus {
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
    }
}

async fn refresh_account_tokens(
    client: &reqwest::Client,
    secrets: &Arc<dyn SecretStore>,
    refresh_token: &str,
    install_id: &str,
) -> Result<(AccountTokens, ProAccountStatus), String> {
    if refresh_token.is_empty() {
        return Err("missing refresh token".into());
    }
    let resp = client
        .post(format!("{}/v1/auth/refresh", pro_base_url()))
        .json(&json!({
            "refresh_token": refresh_token,
            "install_id": install_id,
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach AnyProfile Pro server: {e}"))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "refresh account failed"));
    }
    let body: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid Pro refresh response: {e}"))?;
    let tokens: AccountTokens = body
        .get("tokens")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or_else(|| "Pro refresh response missing tokens".to_string())?;
    if tokens.access_token.is_empty() {
        return Err("Pro refresh response returned empty access token".into());
    }
    save_account_tokens(secrets, &tokens)?;
    let acct = body
        .get("account")
        .map(parse_account_status)
        .unwrap_or_else(|| ProAccountStatus {
            signed_in: true,
            ..Default::default()
        });
    if !acct.email.is_empty() {
        let _ = secrets.set(PRO_VAULT, PRO_ACCOUNT_EMAIL, acct.email.as_bytes());
    }
    Ok((tokens, acct))
}

pub async fn activate_key(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    key: &str,
    app_version: &str,
) -> Result<ProStatus, String> {
    let trimmed = key.trim().to_uppercase();
    if trimmed.is_empty() {
        return Err("license key is empty".into());
    }
    let _ = ensure_device_seed(secrets);
    let dev_pub = device_public_key_b64(secrets).unwrap_or_default();
    let client = http_client()?;
    let url = format!("{}/v1/activate", pro_base_url());
    let resp = client
        .post(&url)
        .json(&json!({
            "key": trimmed,
            "install_id": install_id,
            "device_pubkey": dev_pub,
            "app": app_version,
            "platform": host_platform(),
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach AnyProfile Pro server: {e}"))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "Pro activation failed"));
    }
    let body: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid Pro server response: {e}"))?;
    if let Some(cert) = extract_cert(&body) {
        verify_certificate_for_device(cert, Some(&dev_pub))?;
        secrets
            .set(PRO_VAULT, PRO_ACCOUNT_CERT, cert.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    secrets
        .set(PRO_VAULT, PRO_ACCOUNT_LICENSE, trimmed.as_bytes())
        .map_err(|e| e.to_string())?;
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
            "platform": host_platform(),
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach AnyProfile Pro server: {e}"))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "gift redemption failed"));
    }
    let body: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid Pro server response: {e}"))?;
    if let Some(key) = body.get("key").and_then(Value::as_str) {
        let _ = secrets.set(PRO_VAULT, PRO_ACCOUNT_LICENSE, key.as_bytes());
    }
    if let Some(cert) = extract_cert(&body) {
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
            .post(format!("{}/v1/device/remove", pro_base_url()))
            .json(&json!({ "key": key.trim(), "install_id": install_id }))
            .send()
            .await;
    }
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_LICENSE);
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_CERT);
    Ok(())
}

pub async fn portal_url(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
) -> Result<String, String> {
    let client = http_client()?;
    if let Ok(raw_key) = secrets.get(PRO_VAULT, PRO_ACCOUNT_LICENSE)
        && let Ok(key) = String::from_utf8(raw_key)
        && !key.trim().is_empty()
    {
        let resp = client
            .post(format!("{}/portal", pro_base_url()))
            .json(&json!({ "key": key.trim() }))
            .send()
            .await
            .map_err(|e| format!("cannot reach Pro server: {e}"))?;
        let status = resp.status();
        let raw = resp.text().await.unwrap_or_default();
        if !status.is_success() {
            return Err(server_error_msg(status, &raw, "billing portal failed"));
        }
        let body: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
        if let Some(u) = body.get("url").and_then(Value::as_str) {
            return Ok(u.to_string());
        }
        return Err("Pro portal response missing URL".into());
    }
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return Err("no key or signed-in Pro account on this computer".into());
    }
    let resp = client
        .post(format!("{}/v1/account/portal", pro_base_url()))
        .bearer_auth(&tokens.access_token)
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    let resp = if !resp.status().is_success() && !tokens.refresh_token.is_empty() {
        let (t2, _) =
            refresh_account_tokens(&client, secrets, &tokens.refresh_token, install_id).await?;
        client
            .post(format!("{}/v1/account/portal", pro_base_url()))
            .bearer_auth(&t2.access_token)
            .send()
            .await
            .map_err(|e| format!("cannot reach Pro server: {e}"))?
    } else {
        resp
    };
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "billing portal failed"));
    }
    let body: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    body.get("url")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "Pro portal response missing URL".to_string())
}

pub async fn license_devices(secrets: &Arc<dyn SecretStore>) -> Result<Vec<DeviceInfo>, String> {
    let cert_raw = secrets
        .get(PRO_VAULT, PRO_ACCOUNT_CERT)
        .map_err(|_| "no active Pro certificate".to_string())?;
    let cert = verify_certificate(&String::from_utf8_lossy(&cert_raw))?;
    let now = chrono::Utc::now().timestamp();
    let (pub_b64, sig) = device_proof_b64(secrets, &cert.license_id, now)?;
    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/license/devices", pro_base_url()))
        .json(&json!({
            "license_id": cert.license_id,
            "device_pubkey": pub_b64,
            "ts": now,
            "sig": sig,
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "Pro devices request failed"));
    }
    let body: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let list = body
        .get("devices")
        .cloned()
        .unwrap_or_else(|| body.clone());
    serde_json::from_value::<Vec<DeviceInfo>>(list).map_err(|e| e.to_string())
}

pub async fn remove_license_device(
    secrets: &Arc<dyn SecretStore>,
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
    let (pub_b64, sig) = device_proof_b64(secrets, &cert.license_id, now)?;
    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/license/device/remove", pro_base_url()))
        .json(&json!({
            "license_id": cert.license_id,
            "device_pubkey": pub_b64,
            "ts": now,
            "sig": sig,
            "install_id": target_install_id.trim(),
        }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "remove device failed"));
    }
    Ok(())
}

pub async fn account_status(secrets: &Arc<dyn SecretStore>, install_id: &str) -> ProAccountStatus {
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return ProAccountStatus::default();
    }
    let Ok(client) = http_client() else {
        return ProAccountStatus::default();
    };
    let url = format!("{}/v1/account", pro_base_url());
    match client
        .get(&url)
        .bearer_auth(&tokens.access_token)
        .send()
        .await
    {
        Ok(resp) if resp.status().is_success() => {
            if let Ok(v) = resp.json::<Value>().await {
                let st = parse_account_status(&v);
                if !st.email.is_empty() {
                    let _ = secrets.set(PRO_VAULT, PRO_ACCOUNT_EMAIL, st.email.as_bytes());
                }
                return st;
            }
            ProAccountStatus::default()
        }
        Ok(resp) => {
            let status = resp.status();
            if !tokens.refresh_token.is_empty() {
                match refresh_account_tokens(&client, secrets, &tokens.refresh_token, install_id)
                    .await
                {
                    Ok((_, acct)) => return acct,
                    Err(e) => {
                        return ProAccountStatus {
                            signed_in: false,
                            error: e,
                            ..Default::default()
                        };
                    }
                }
            }
            ProAccountStatus {
                signed_in: false,
                error: format!("account status HTTP {status}"),
                ..Default::default()
            }
        }
        Err(e) => {
            if !tokens.refresh_token.is_empty()
                && let Ok((_, acct)) =
                    refresh_account_tokens(&client, secrets, &tokens.refresh_token, install_id)
                        .await
            {
                return acct;
            }
            ProAccountStatus {
                signed_in: false,
                error: e.to_string(),
                ..Default::default()
            }
        }
    }
}

pub async fn account_link(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    key: &str,
    app_version: &str,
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
    let mut access = tokens.access_token.clone();
    let resp = client
        .post(format!("{}/v1/account/link-license", pro_base_url()))
        .bearer_auth(&access)
        .json(&json!({ "key": trimmed }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    let resp = if !resp.status().is_success() && !tokens.refresh_token.is_empty() {
        let (t2, _) =
            refresh_account_tokens(&client, secrets, &tokens.refresh_token, install_id).await?;
        access = t2.access_token;
        client
            .post(format!("{}/v1/account/link-license", pro_base_url()))
            .bearer_auth(&access)
            .json(&json!({ "key": trimmed }))
            .send()
            .await
            .map_err(|e| format!("cannot reach Pro server: {e}"))?
    } else {
        resp
    };
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "account link failed"));
    }
    let _ = account_activate(secrets, install_id, app_version).await;
    Ok(account_status(secrets, install_id).await)
}

pub async fn account_devices(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
) -> Result<Vec<AccountDevice>, String> {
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
    let resp = if !resp.status().is_success() && !tokens.refresh_token.is_empty() {
        let (t2, _) =
            refresh_account_tokens(&client, secrets, &tokens.refresh_token, install_id).await?;
        client
            .get(format!("{}/v1/account/devices", pro_base_url()))
            .bearer_auth(&t2.access_token)
            .send()
            .await
            .map_err(|e| format!("cannot reach Pro server: {e}"))?
    } else {
        resp
    };
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "account devices failed"));
    }
    let body: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    let list = body
        .get("devices")
        .cloned()
        .unwrap_or_else(|| body.clone());
    serde_json::from_value::<Vec<AccountDevice>>(list).map_err(|e| e.to_string())
}

pub async fn account_remove_device(
    secrets: &Arc<dyn SecretStore>,
    current_install_id: &str,
    target_install_id: &str,
) -> Result<(), String> {
    if target_install_id.trim().is_empty() {
        return Err("install_id is required".into());
    }
    let tokens = read_account_tokens(secrets);
    if tokens.access_token.is_empty() {
        return Err("sign in to your AnyProfile account first".into());
    }
    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/account/devices/remove", pro_base_url()))
        .bearer_auth(&tokens.access_token)
        .json(&json!({ "install_id": target_install_id.trim() }))
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    let resp = if !resp.status().is_success() && !tokens.refresh_token.is_empty() {
        let (t2, _) = refresh_account_tokens(
            &client,
            secrets,
            &tokens.refresh_token,
            current_install_id,
        )
        .await?;
        client
            .post(format!("{}/v1/account/devices/remove", pro_base_url()))
            .bearer_auth(&t2.access_token)
            .json(&json!({ "install_id": target_install_id.trim() }))
            .send()
            .await
            .map_err(|e| format!("cannot reach Pro server: {e}"))?
    } else {
        resp
    };
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "remove account device failed"));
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
    let payload = json!({
        "install_id": install_id,
        "device_pubkey": dev_pub,
        "app": app_version,
        "platform": host_platform(),
    });
    let resp = client
        .post(format!("{}/v1/account/activate", pro_base_url()))
        .bearer_auth(&tokens.access_token)
        .json(&payload)
        .send()
        .await
        .map_err(|e| format!("cannot reach Pro server: {e}"))?;
    let resp = if !resp.status().is_success() && !tokens.refresh_token.is_empty() {
        let (t2, _) =
            refresh_account_tokens(&client, secrets, &tokens.refresh_token, install_id).await?;
        client
            .post(format!("{}/v1/account/activate", pro_base_url()))
            .bearer_auth(&t2.access_token)
            .json(&payload)
            .send()
            .await
            .map_err(|e| format!("cannot reach Pro server: {e}"))?
    } else {
        resp
    };
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "account activate failed"));
    }
    let body: Value = serde_json::from_str(&raw).map_err(|e| e.to_string())?;
    if let Some(key) = body.get("key").and_then(Value::as_str) {
        let _ = secrets.set(PRO_VAULT, PRO_ACCOUNT_LICENSE, key.as_bytes());
    }
    if let Some(cert) = extract_cert(&body) {
        verify_certificate_for_device(cert, Some(&dev_pub))?;
        secrets
            .set(PRO_VAULT, PRO_ACCOUNT_CERT, cert.as_bytes())
            .map_err(|e| e.to_string())?;
    }
    Ok(read_status(secrets))
}

pub async fn submit_feedback(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    app_version: &str,
    input: &FeedbackInput,
    diagnostics: Option<&str>,
) -> Result<FeedbackReceipt, String> {
    let msg = input.message.trim();
    if msg.chars().count() < 5 {
        return Err("feedback message must be at least 5 characters".into());
    }
    if msg.chars().count() > 4000 {
        return Err("feedback message exceeds 4000 characters".into());
    }
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let mut payload = json!({
        "kind": if input.kind.trim().is_empty() { "other" } else { input.kind.trim() },
        "rating": input.rating.min(5),
        "message": msg,
        "email": input.email.trim(),
        "install_id": install_id,
        "app_version": app_version,
        "platform": host_platform(),
        "page": input.page.trim(),
    });
    if let Some(diag) = diagnostics
        && !diag.trim().is_empty()
    {
        payload["diagnostics"] = Value::String(diag.chars().take(4000).collect());
    }
    let url = format!("{}/v1/feedback", pro_base_url());
    let mut req = client.post(url).json(&payload);
    let tokens = read_account_tokens(secrets);
    if !tokens.access_token.is_empty() {
        req = req.bearer_auth(&tokens.access_token);
    }
    let res = req
        .send()
        .await
        .map_err(|e| format!("could not reach feedback server: {e}"))?;
    let status = res.status();
    let raw = res.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "feedback failed"));
    }
    let body: Value = serde_json::from_str(&raw).unwrap_or(Value::Null);
    let id = body["id"].as_str().unwrap_or_default().trim();
    if body["ok"] != true || id.is_empty() {
        return Err("feedback delivery could not be confirmed".into());
    }
    Ok(FeedbackReceipt { id: id.to_owned() })
}

pub fn sign_out_account(secrets: &Arc<dyn SecretStore>) {
    let access = read_account_tokens(secrets).access_token;
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_ACCESS);
    let _ = secrets.delete(PRO_VAULT, PRO_ACCOUNT_EMAIL);
    let _ = secrets.delete(PRO_VAULT, LEGACY_ACCOUNT_TOKENS);
    if !access.is_empty()
        && let Ok(handle) = tokio::runtime::Handle::try_current()
    {
        handle.spawn(async move {
            if let Ok(client) = http_client() {
                let _ = client
                    .post(format!("{}/v1/auth/logout", pro_base_url()))
                    .bearer_auth(&access)
                    .send()
                    .await;
            }
        });
    }
}

/// Refreshes the stored Pro license certificate against the server when a key or account token is present.
/// Falls back to cached local certificate status when offline or when no credentials are stored.
pub async fn refresh_certificate(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    app_version: &str,
) -> ProStatus {
    if let Ok(raw_cert) = secrets.get(PRO_VAULT, PRO_ACCOUNT_CERT)
        && let Ok(tok) = String::from_utf8(raw_cert)
        && let Ok(cert) = verify_certificate_for_device(&tok, device_public_key_b64(secrets).as_deref())
        && let Ok(client) = http_client()
    {
        let now = chrono::Utc::now().timestamp();
        if let Ok((dev_pub, sig)) = device_proof_b64(secrets, &cert.license_id, now)
            && let Ok(resp) = client
                .post(format!("{}/v1/license/refresh", pro_base_url()))
                .json(&json!({
                    "license_id": cert.license_id,
                    "device_pubkey": dev_pub,
                    "ts": now,
                    "sig": sig,
                }))
                .send()
                .await
            && resp.status().is_success()
            && let Ok(body) = resp.json::<Value>().await
            && let Some(fresh) = extract_cert(&body)
            && verify_certificate_for_device(fresh, Some(&dev_pub)).is_ok()
            && secrets
                .set(PRO_VAULT, PRO_ACCOUNT_CERT, fresh.as_bytes())
                .is_ok()
        {
            return read_status(secrets);
        }
    }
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

fn random_url_token(n: usize) -> Result<String, String> {
    let mut bytes = vec![0u8; n];
    getrandom::getrandom(&mut bytes).map_err(|e| e.to_string())?;
    Ok(B64_URL.encode(bytes))
}

/// Runs a localhost PKCE OAuth callback listener for Pro account sign-in via `/auth/google/start`,
/// exchanges the returned ticket at `/v1/auth/device`, saves tokens/email, activates any attached
/// license, and returns the live account status.
pub async fn account_login_oauth<F>(
    secrets: &Arc<dyn SecretStore>,
    install_id: &str,
    app_version: &str,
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
    let expected_state = random_url_token(32)?;
    let verifier = random_url_token(48)?;
    let challenge = B64_URL.encode(Sha256::digest(verifier.as_bytes()));

    let mut login_url = url::Url::parse(&format!("{}/auth/google/start", pro_base_url()))
        .map_err(|e| format!("invalid Pro URL: {e}"))?;
    login_url
        .query_pairs_mut()
        .append_pair("port", &port.to_string())
        .append_pair("state", &expected_state)
        .append_pair("challenge", &challenge);
    open_browser(login_url.as_str())?;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(300);
    let ticket = loop {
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
        let mut ticket = String::new();
        for (k, v) in parsed.query_pairs() {
            match k.as_ref() {
                "state" => got_state = v.into_owned(),
                "ticket" => ticket = v.into_owned(),
                _ => {}
            }
        }
        if got_state != expected_state {
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nstate mismatch")
                .await;
            continue;
        }
        if ticket.is_empty() {
            let _ = stream
                .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain\r\nConnection: close\r\n\r\nmissing ticket")
                .await;
            continue;
        }
        let html = "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nConnection: close\r\n\r\n<!doctype html><meta charset=utf-8><title>AnyProfile</title><body style=\"font-family:system-ui;padding:40px\">Signed in. You can close this tab and return to AnyProfile.<script>history.replaceState(null, \"\", \"/callback\");setTimeout(function(){window.close()},600)</script></body>";
        let _ = stream.write_all(html.as_bytes()).await;
        break ticket;
    };

    let client = http_client()?;
    let resp = client
        .post(format!("{}/v1/auth/device", pro_base_url()))
        .json(&json!({
            "ticket": ticket,
            "verifier": verifier,
            "install_id": install_id,
        }))
        .send()
        .await
        .map_err(|e| format!("exchange sign-in ticket: {e}"))?;
    let status = resp.status();
    let raw = resp.text().await.unwrap_or_default();
    if !status.is_success() {
        return Err(server_error_msg(status, &raw, "account sign-in failed"));
    }
    let body: Value =
        serde_json::from_str(&raw).map_err(|e| format!("invalid sign-in response: {e}"))?;
    let tokens: AccountTokens = body
        .get("tokens")
        .cloned()
        .and_then(|v| serde_json::from_value(v).ok())
        .ok_or_else(|| "sign-in response missing tokens".to_string())?;
    if tokens.access_token.is_empty() {
        return Err("sign-in response did not include an access token".into());
    }
    save_account_tokens(secrets, &tokens)?;

    let exchanged = body
        .get("account")
        .map(parse_account_status)
        .unwrap_or_else(|| ProAccountStatus {
            signed_in: true,
            ..Default::default()
        });
    if !exchanged.email.is_empty() {
        let _ = secrets.set(PRO_VAULT, PRO_ACCOUNT_EMAIL, exchanged.email.as_bytes());
    }
    if exchanged.license.is_some() {
        let _ = account_activate(secrets, install_id, app_version).await;
    }
    Ok(account_status(secrets, install_id).await)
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

    static TEST_URL_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    #[tokio::test]
    async fn oauth_pkce_login_refresh_and_account_endpoints_match_server_contract() {
        let _guard = TEST_URL_LOCK.lock().await;
        use std::sync::Mutex;
        use storage_core::secrets::MemorySecretStore;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let seen_paths: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let seen_clone = Arc::clone(&seen_paths);
        let expected_challenge: Arc<Mutex<String>> = Arc::new(Mutex::new(String::new()));
        let ch_clone = Arc::clone(&expected_challenge);

        let ln = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = ln.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let mut account_hits = 0usize;
            for _ in 0..8 {
                let Ok((mut s, _)) = ln.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 16384];
                let n = s.read(&mut buf).await.unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]).into_owned();
                let first = req.lines().next().unwrap_or_default().to_string();
                let mut parts = first.split_whitespace();
                let method = parts.next().unwrap_or_default().to_string();
                let path = parts.next().unwrap_or_default().to_string();
                let body = req.split("\r\n\r\n").nth(1).unwrap_or_default();
                seen_clone.lock().unwrap().push(format!("{method} {path}"));

                let (status, resp_body) = match (method.as_str(), path.as_str()) {
                    ("POST", "/v1/auth/device") => {
                        let v: Value = serde_json::from_str(body).unwrap();
                        assert_eq!(v["ticket"], "tkt-123");
                        assert_eq!(v["install_id"], "inst-test");
                        let verifier = v["verifier"].as_str().unwrap();
                        let got_ch = B64_URL.encode(Sha256::digest(verifier.as_bytes()));
                        assert_eq!(got_ch, *ch_clone.lock().unwrap());
                        (
                            "200 OK",
                            json!({
                                "tokens": {
                                    "access_token": "acc-1",
                                    "refresh_token": "ref-1",
                                    "access_expires_at": 0,
                                    "refresh_expires_at": 0
                                },
                                "account": {
                                    "signed_in": true,
                                    "email": "user@example.com",
                                    "name": "Test User"
                                }
                            })
                            .to_string(),
                        )
                    }
                    ("GET", "/v1/account") => {
                        account_hits += 1;
                        if account_hits == 1 {
                            (
                                "200 OK",
                                json!({
                                    "signed_in": true,
                                    "email": "user@example.com",
                                    "name": "Test User"
                                })
                                .to_string(),
                            )
                        } else {
                            ("401 Unauthorized", json!({"error": "expired"}).to_string())
                        }
                    }
                    ("POST", "/v1/auth/refresh") => {
                        let v: Value = serde_json::from_str(body).unwrap();
                        assert_eq!(v["refresh_token"], "ref-1");
                        assert_eq!(v["install_id"], "inst-test");
                        (
                            "200 OK",
                            json!({
                                "tokens": {
                                    "access_token": "acc-2",
                                    "refresh_token": "ref-2"
                                },
                                "account": {
                                    "signed_in": true,
                                    "email": "user@example.com",
                                    "name": "Refreshed User"
                                }
                            })
                            .to_string(),
                        )
                    }
                    ("POST", "/v1/account/link-license") => {
                        let v: Value = serde_json::from_str(body).unwrap();
                        assert_eq!(v["key"], "APRO-TEST-KEY");
                        (
                            "200 OK",
                            json!({"signed_in": true, "email": "user@example.com"}).to_string(),
                        )
                    }
                    ("POST", "/v1/account/devices/remove") => {
                        let v: Value = serde_json::from_str(body).unwrap();
                        assert_eq!(v["install_id"], "other-mac");
                        ("200 OK", "{}".to_string())
                    }
                    _ => ("404 Not Found", json!({"error": "not_found"}).to_string()),
                };
                let http = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = s.write_all(http.as_bytes()).await;
            }
        });

        *TEST_BASE_URL.lock().unwrap() = Some(format!("http://{addr}"));
        let secrets: Arc<dyn SecretStore> = Arc::new(MemorySecretStore::new());

        let ch_setter = Arc::clone(&expected_challenge);
        let st = account_login_oauth(&secrets, "inst-test", "2.1.3", move |url| {
            let parsed = url::Url::parse(url).unwrap();
            assert_eq!(parsed.path(), "/auth/google/start");
            let mut port = String::new();
            let mut state = String::new();
            let mut challenge = String::new();
            for (k, v) in parsed.query_pairs() {
                match k.as_ref() {
                    "port" => port = v.into_owned(),
                    "state" => state = v.into_owned(),
                    "challenge" => challenge = v.into_owned(),
                    _ => {}
                }
            }
            assert!(!port.is_empty());
            assert_eq!(state.len(), 43);
            assert_eq!(challenge.len(), 43);
            *ch_setter.lock().unwrap() = challenge;

            // Simulate stray bad-state hit followed by real Google OAuth callback.
            tokio::spawn(async move {
                let c = reqwest::Client::new();
                let bad = c
                    .get(format!("http://127.0.0.1:{port}/callback?state=wrong&ticket=bad"))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(bad.status(), reqwest::StatusCode::BAD_REQUEST);
                let ok = c
                    .get(format!(
                        "http://127.0.0.1:{port}/callback?state={state}&ticket=tkt-123"
                    ))
                    .send()
                    .await
                    .unwrap();
                assert_eq!(ok.status(), reqwest::StatusCode::OK);
            });
            Ok(())
        })
        .await
        .unwrap();

        assert!(st.signed_in);
        assert_eq!(st.email, "user@example.com");

        // Second account_status triggers 401 -> /v1/auth/refresh flow.
        let refreshed = account_status(&secrets, "inst-test").await;
        assert!(refreshed.signed_in);
        assert_eq!(refreshed.name, "Refreshed User");

        // Link license & remove account device hit exact server paths.
        account_remove_device(&secrets, "inst-test", "other-mac")
            .await
            .unwrap();
        let _ = account_link(&secrets, "inst-test", "APRO-TEST-KEY", "2.1.3").await;

        *TEST_BASE_URL.lock().unwrap() = None;
        server.abort();

        let paths = seen_paths.lock().unwrap();
        assert!(paths.contains(&"POST /v1/auth/device".to_string()));
        assert!(paths.contains(&"GET /v1/account".to_string()));
        assert!(paths.contains(&"POST /v1/auth/refresh".to_string()));
        assert!(paths.contains(&"POST /v1/account/link-license".to_string()));
        assert!(paths.contains(&"POST /v1/account/devices/remove".to_string()));
    }

    #[tokio::test]
    async fn submit_feedback_sends_payload_and_respects_diagnostics_opt_in() {
        use std::sync::Mutex;
        let _guard = TEST_URL_LOCK.lock().await;
        let seen = Arc::new(Mutex::new(Vec::<Value>::new()));
        let seen_srv = seen.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for request in 0..3 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = vec![0u8; 8192];
                let n = tokio::io::AsyncReadExt::read(&mut stream, &mut buf)
                    .await
                    .unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                if let Some((_, body)) = raw.split_once("\r\n\r\n")
                    && let Ok(v) = serde_json::from_str::<Value>(body)
                {
                    seen_srv.lock().unwrap().push(v);
                }
                let resp = if request == 2 {
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}"
                } else {
                    "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: 23\r\n\r\n{\"id\":\"fb-1\",\"ok\":true}"
                };
                let _ = tokio::io::AsyncWriteExt::write_all(&mut stream, resp.as_bytes()).await;
            }
        });
        *TEST_BASE_URL.lock().unwrap() = Some(format!("http://{addr}"));
        let secrets: Arc<dyn SecretStore> = Arc::new(storage_core::MemorySecretStore::new());

        let r1 = submit_feedback(
            &secrets,
            "inst-fb",
            "2.2.1",
            &FeedbackInput {
                kind: "bug".into(),
                rating: 4,
                message: "Test feedback message".into(),
                email: "user@example.com".into(),
                include_diagnostics: false,
                page: "settings".into(),
            },
            None,
        )
        .await
        .unwrap();
        assert_eq!(r1.id, "fb-1");

        let _ = submit_feedback(
            &secrets,
            "inst-fb",
            "2.2.1",
            &FeedbackInput {
                kind: "feature".into(),
                rating: 5,
                message: "Include diagnostics test".into(),
                email: String::new(),
                include_diagnostics: true,
                page: "mobile".into(),
            },
            Some("AnyProfile 2.2.1\nOS: macOS"),
        )
        .await
        .unwrap();

        let missing_receipt = submit_feedback(
            &secrets,
            "inst-fb",
            "2.2.1",
            &FeedbackInput {
                message: "Missing receipt".into(),
                ..Default::default()
            },
            None,
        )
        .await;
        *TEST_BASE_URL.lock().unwrap() = None;
        server.abort();
        assert!(missing_receipt.is_err());

        let captured = seen.lock().unwrap();
        assert_eq!(captured.len(), 3);
        assert!(captured[0].get("diagnostics").is_none());
        assert_eq!(
            captured[1]["diagnostics"].as_str(),
            Some("AnyProfile 2.2.1\nOS: macOS")
        );
    }
}
