// SPDX-License-Identifier: AGPL-3.0-or-later

//! Signed in-app updater compatible with legacy Go `latest.json` manifests and Ed25519 release signatures.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64_STD;
use futures_util::StreamExt;
use ring::signature::{ED25519, UnparsedPublicKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const DEFAULT_MANIFEST_URL: &str =
    "https://github.com/D0bby999/anyprofile/releases/latest/download/latest.json";
pub const ENV_MANIFEST_URL: &str = "ANYPROFILE_UPDATE_URL";

// Same Ed25519 release verification key as legacy Go internal/update/update.go.
pub const RELEASE_PUBKEY_B64: &str = "f+DenBOqPGKEMgvdeLCZuI8d4UDitMZdbQ/zpQO5Fc4=";

const MAX_ASSET_BYTES: u64 = 512 << 20;

/// Returns true when running as a Microsoft Store MSIX package where in-app self-update is disallowed.
pub fn store_managed() -> bool {
    #[cfg(target_os = "windows")]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetCurrentPackageFullName(
                package_full_name_length: *mut u32,
                package_full_name: *mut u16,
            ) -> i32;
        }
        let mut len: u32 = 0;
        let rc = unsafe { GetCurrentPackageFullName(&mut len, std::ptr::null_mut()) };
        // ERROR_SUCCESS (0) or ERROR_INSUFFICIENT_BUFFER (122) means MSIX package identity exists.
        rc == 0 || rc == 122
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}
#[cfg(target_os = "macos")]
const BUNDLE_NAME: &str = "AnyProfile.app";
#[cfg(target_os = "macos")]
const BUNDLE_ID: &str = "dev.anyprofile.app";
#[cfg(target_os = "macos")]
const STAGING_DIR: &str = ".AnyProfile-update";
#[cfg(target_os = "macos")]
const OLD_BUNDLE: &str = ".AnyProfile-old.app";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Asset {
    pub url: String,
    pub sha256: String,
    pub sig: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Manifest {
    pub version: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub assets: HashMap<String, Asset>,
    #[serde(default)]
    pub engines: Option<Box<serde_json::value::RawValue>>,
    #[serde(default, rename = "enginesSig")]
    pub engines_sig: String,
}

pub fn platform() -> &'static str {
    let os = match std::env::consts::OS {
        "macos" => "darwin",
        "windows" => "windows",
        other => other,
    };
    let arch = match std::env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        other => other,
    };
    match (os, arch) {
        ("darwin", "arm64") => "darwin-arm64",
        ("darwin", "amd64") => "darwin-amd64",
        ("windows", "amd64") => "windows-amd64",
        ("windows", "arm64") => "windows-arm64",
        ("linux", "amd64") => "linux-amd64",
        ("linux", "arm64") => "linux-arm64",
        _ => "unknown",
    }
}

pub fn manifest_url() -> String {
    std::env::var(ENV_MANIFEST_URL)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_MANIFEST_URL.to_string())
}

pub fn signed_asset_message(version: &str, plat: &str, sha256_hex: &str) -> Vec<u8> {
    format!("anyprofile-update\n{version}\n{plat}\n{sha256_hex}").into_bytes()
}

/// Strips JSON whitespace outside strings without altering object key order (matches Go's `json.Compact`).
pub fn compact_json_bytes(raw: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(raw.len());
    let mut in_str = false;
    let mut escaped = false;
    for &b in raw {
        if in_str {
            out.push(b);
            if escaped {
                escaped = false;
            } else if b == b'\\' {
                escaped = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else {
            match b {
                b'"' => {
                    in_str = true;
                    out.push(b);
                }
                b' ' | b'\t' | b'\r' | b'\n' => {}
                _ => out.push(b),
            }
        }
    }
    out
}

pub fn engines_signed_message(raw_json: &[u8]) -> Vec<u8> {
    let compact = compact_json_bytes(raw_json);
    let mut msg = Vec::with_capacity("anyprofile-engines\n".len() + compact.len());
    msg.extend_from_slice(b"anyprofile-engines\n");
    msg.extend_from_slice(&compact);
    msg
}

pub fn verify_asset_sig_with_key(
    pub_bytes: &[u8],
    version: &str,
    plat: &str,
    sha256_hex: &str,
    sig_b64: &str,
) -> Result<(), String> {
    if sha256_hex.len() != 64 || !sha256_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("update asset checksum is malformed".into());
    }
    let sig = B64_STD
        .decode(sig_b64.trim())
        .map_err(|_| "update signature is not valid base64".to_string())?;
    let msg = signed_asset_message(version, plat, sha256_hex);
    UnparsedPublicKey::new(&ED25519, pub_bytes)
        .verify(&msg, &sig)
        .map_err(|_| "update asset signature is not valid".to_string())
}

pub fn verify_asset_sig(
    version: &str,
    plat: &str,
    sha256_hex: &str,
    sig_b64: &str,
) -> Result<(), String> {
    let pub_bytes = B64_STD
        .decode(RELEASE_PUBKEY_B64)
        .map_err(|_| "built-in release public key invalid".to_string())?;
    verify_asset_sig_with_key(&pub_bytes, version, plat, sha256_hex, sig_b64)
}

pub fn verify_engines_with_key(
    pub_bytes: &[u8],
    raw_json: &[u8],
    sig_b64: &str,
) -> Result<serde_json::Value, String> {
    let sig = B64_STD
        .decode(sig_b64.trim())
        .map_err(|_| "engine list signature is not valid base64".to_string())?;
    let msg = engines_signed_message(raw_json);
    UnparsedPublicKey::new(&ED25519, pub_bytes)
        .verify(&msg, &sig)
        .map_err(|_| "the engine list is not signed by AnyProfile's release key".to_string())?;
    serde_json::from_slice(raw_json).map_err(|e| format!("parse signed engine list: {e}"))
}

pub fn verify_engines(raw_json: &[u8], sig_b64: &str) -> Result<serde_json::Value, String> {
    let pub_bytes = B64_STD
        .decode(RELEASE_PUBKEY_B64)
        .map_err(|_| "built-in release public key invalid".to_string())?;
    verify_engines_with_key(&pub_bytes, raw_json, sig_b64)
}

pub async fn fetch_manifest(app_version: &str) -> Result<Manifest, String> {
    let client = reqwest::Client::builder()
        .user_agent(format!("AnyProfile/{app_version}"))
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|e| e.to_string())?;
    let url = manifest_url();
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| format!("fetch update manifest: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("update server answered {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("read update manifest: {e}"))?;
    if bytes.len() > (1 << 20) {
        return Err("update manifest is too large".into());
    }
    let m: Manifest =
        serde_json::from_slice(&bytes).map_err(|e| format!("parse update manifest: {e}"))?;
    if m.version.trim().is_empty() {
        return Err("update manifest missing version".into());
    }
    Ok(m)
}

pub async fn download_verified_asset<F>(
    app_version: &str,
    manifest: &Manifest,
    dst_dir: &Path,
    mut on_progress: F,
) -> Result<PathBuf, String>
where
    F: FnMut(u64, u64),
{
    let plat = platform();
    let asset = manifest
        .assets
        .get(plat)
        .ok_or_else(|| format!("this release has no file for {plat}"))?;
    let allow_http_local = std::env::var(ENV_MANIFEST_URL).is_ok()
        && (asset.url.starts_with("http://127.0.0.1") || asset.url.starts_with("http://localhost"));
    if !asset.url.starts_with("https://") && !allow_http_local {
        return Err("update file is not served over https".into());
    }
    // Verify manifest signature before downloading untrusted bytes.
    verify_asset_sig(&manifest.version, plat, &asset.sha256, &asset.sig)?;

    let client = reqwest::Client::builder()
        .user_agent(format!("AnyProfile/{app_version}"))
        .timeout(Duration::from_secs(300))
        .build()
        .map_err(|e| e.to_string())?;
    let resp = client
        .get(&asset.url)
        .send()
        .await
        .map_err(|e| format!("download update: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("download update failed: HTTP {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    fs::create_dir_all(dst_dir).map_err(|e| e.to_string())?;
    let ext = if plat.starts_with("windows") {
        "exe"
    } else {
        "zip"
    };
    let tmp = dst_dir.join(format!("AnyProfile-{}-{plat}.{ext}.part", manifest.version));
    let dst = dst_dir.join(format!("AnyProfile-{}-{plat}.{ext}", manifest.version));
    let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut done: u64 = 0;
    on_progress(0, total);

    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("download update: {e}")
        })?;
        f.write_all(&chunk).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
        hasher.update(&chunk);
        done += chunk.len() as u64;
        if done > MAX_ASSET_BYTES {
            let _ = fs::remove_file(&tmp);
            return Err("update archive exceeds maximum allowed size".into());
        }
        on_progress(done, total);
    }
    f.sync_all().map_err(|e| e.to_string())?;
    drop(f);

    let got_sha = hex::encode(hasher.finalize());
    if got_sha != asset.sha256.to_ascii_lowercase() {
        let _ = fs::remove_file(&tmp);
        return Err("downloaded update checksum does not match manifest".into());
    }
    fs::rename(&tmp, &dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })?;
    Ok(dst)
}

#[cfg(target_os = "macos")]
fn installed_app_bundle() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_str = exe.to_string_lossy();
    if exe_str.contains("/AppTranslocation/") {
        return Err("macOS runs AnyProfile from a read-only copy; move AnyProfile.app to Applications, open it from there and update again".into());
    }
    let resolved = fs::canonicalize(&exe).unwrap_or(exe);
    let app = resolved
        .parent()
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or_else(|| format!("AnyProfile is not running from an app bundle ({})", resolved.display()))?;
    let app_str = app.to_string_lossy();
    if !app_str.ends_with(".app") {
        return Err(format!("AnyProfile is not running from an app bundle ({})", resolved.display()));
    }
    if app_str.contains("/AppTranslocation/") {
        return Err("macOS runs AnyProfile from a read-only copy; move AnyProfile.app to Applications, open it from there and update again".into());
    }
    Ok(app.to_path_buf())
}

#[cfg(target_os = "macos")]
pub fn apply_update(pkg_path: &Path, pid: u32) -> Result<(), String> {
    use std::os::unix::process::CommandExt;
    use std::process::Command;

    let app = installed_app_bundle()?;
    let parent = app
        .parent()
        .ok_or_else(|| "cannot determine app parent directory".to_string())?;
    let staging = parent.join(STAGING_DIR);
    let _ = fs::remove_dir_all(&staging);
    fs::create_dir_all(&staging).map_err(|e| {
        format!(
            "cannot write in {}; move AnyProfile.app to Applications ({e})",
            parent.display()
        )
    })?;

    let status = Command::new("/usr/bin/ditto")
        .args(["-x", "-k"])
        .arg(pkg_path)
        .arg(&staging)
        .status()
        .map_err(|e| format!("unpack update: {e}"))?;
    if !status.success() {
        let _ = fs::remove_dir_all(&staging);
        return Err("unpack update zip failed".into());
    }

    let next = staging.join(BUNDLE_NAME);
    let verify = Command::new("/usr/bin/codesign")
        .args(["--verify", "--deep", "--strict"])
        .arg(&next)
        .output()
        .map_err(|e| format!("verify update signature: {e}"))?;
    if !verify.status.success() {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!(
            "the update's code signature is broken: {}",
            String::from_utf8_lossy(&verify.stderr).trim()
        ));
    }
    let id_out = Command::new("/usr/bin/codesign")
        .args(["-dv"])
        .arg(&next)
        .output()
        .map_err(|e| e.to_string())?;
    let id_text = format!(
        "{}{}",
        String::from_utf8_lossy(&id_out.stdout),
        String::from_utf8_lossy(&id_out.stderr)
    );
    if !id_text.contains(&format!("Identifier={BUNDLE_ID}\n")) {
        let _ = fs::remove_dir_all(&staging);
        return Err("the downloaded update bundle identifier is not AnyProfile".into());
    }

    let old = parent.join(OLD_BUNDLE);
    let _ = fs::remove_dir_all(&old);
    if let Err(e) = fs::rename(&app, &old) {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("move old app aside: {e}"));
    }
    if let Err(e) = fs::rename(&next, &app) {
        let _ = fs::rename(&old, &app);
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("put new app in place: {e}"));
    }
    let _ = fs::remove_dir_all(&staging);
    let _ = fs::remove_file(pkg_path);

    let mut cmd = Command::new("/bin/sh");
    cmd.args([
        "-c",
        r#"while kill -0 "$0" 2>/dev/null; do sleep 0.2; done; sleep 0.5; rm -rf "$2"; exec /usr/bin/open "$1""#,
        &pid.to_string(),
        &app.to_string_lossy(),
        &old.to_string_lossy(),
    ]);
    unsafe {
        cmd.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    cmd.spawn()
        .map_err(|e| format!("spawn relauncher: {e}"))?;
    Ok(())
}

#[cfg(target_os = "windows")]
pub fn apply_update(pkg_path: &Path, pid: u32) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;

    if store_managed() {
        return Err("updates for the Microsoft Store edition are delivered through Microsoft Store".into());
    }
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe
        .parent()
        .ok_or_else(|| "cannot determine install directory".to_string())?;
    // Verify write permission before spawning silent per-user installer so Program Files installs fail loudly.
    let probe = dir.join(format!(".ap-upd-probe-{pid}"));
    fs::write(&probe, b"ok").map_err(|e| {
        format!(
            "cannot update {} without administrator permissions; download the latest installer manually ({e})",
            dir.display()
        )
    })?;
    let _ = fs::remove_file(&probe);

    let script = concat!(
        "Wait-Process -Id $env:AP_PID -ErrorAction SilentlyContinue\n",
        "$p = Start-Process -Wait -PassThru -FilePath $env:AP_INSTALLER -ArgumentList ('/S /D=' + $env:AP_DIR)\n",
        "if ($p.ExitCode -eq 0) { Remove-Item -LiteralPath $env:AP_INSTALLER -ErrorAction SilentlyContinue }\n",
        "Start-Process -FilePath $env:AP_EXE"
    );
    Command::new("powershell")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-WindowStyle",
            "Hidden",
            "-Command",
            script,
        ])
        .env("AP_PID", pid.to_string())
        .env("AP_INSTALLER", pkg_path)
        .env("AP_DIR", dir)
        .env("AP_EXE", &exe)
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("launch Windows updater: {e}"))?;
    Ok(())
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub fn apply_update(_pkg_path: &Path, _pid: u32) -> Result<(), String> {
    Err("in-app update apply is only supported on macOS and Windows".into())
}

pub fn clean_stale() {
    #[cfg(target_os = "macos")]
    if let Ok(app) = installed_app_bundle()
        && let Some(parent) = app.parent()
    {
        let _ = fs::remove_dir_all(parent.join(STAGING_DIR));
        let _ = fs::remove_dir_all(parent.join(OLD_BUNDLE));
    }
}
