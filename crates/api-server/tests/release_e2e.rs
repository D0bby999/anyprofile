// SPDX-License-Identifier: AGPL-3.0-or-later

//! Release readiness end-to-end integration tests:
//! 1. Node `scripts/sign-release.mjs` <-> Rust `core_service::updater` Ed25519 interop.
//! 2. Real Vault (AES-256-GCM) + SQLite + ApiServer + MCP + real AnyBrowser Chromium launch/close + APSNAP1 + APBACKUP1.

use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;

use api_server::ApiServer;
use base64::Engine as _;
use core_service::{CoreService, NewProfile, updater};
use storage_core::{Dirs, MemorySecretStore, Store, Vault};
use tempfile::tempdir;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

#[test]
fn sign_release_script_interop_with_rust_updater() {
    let root = repo_root();
    let script = root.join("scripts/sign-release.mjs");
    let engines = root.join("engines.json");
    if !script.exists() || !engines.exists() {
        return;
    }

    let tmp = tempdir().unwrap();
    let dummy_zip = tmp.path().join("AnyProfile-macos-arm64.zip");
    let notes = tmp.path().join("notes.txt");
    let manifest_path = tmp.path().join("latest.json");
    std::fs::write(&dummy_zip, b"release-artifact-payload-bytes").unwrap();
    std::fs::write(&notes, "Release 2.1.0 notes").unwrap();

    let mut seed = [0u8; 32];
    getrandom::getrandom(&mut seed).unwrap();
    let seed_b64 = base64::engine::general_purpose::STANDARD.encode(seed);

    let pub_out = Command::new("node")
        .arg(&script)
        .arg("pubkey")
        .env("UPDATE_SIGNING_KEY", &seed_b64)
        .output()
        .expect("node must be available to test scripts/sign-release.mjs");
    assert!(
        pub_out.status.success(),
        "pubkey failed: {}",
        String::from_utf8_lossy(&pub_out.stderr)
    );
    let pub_b64 = String::from_utf8(pub_out.stdout).unwrap().trim().to_string();
    let pub_bytes = base64::engine::general_purpose::STANDARD
        .decode(&pub_b64)
        .unwrap();
    assert_eq!(pub_bytes.len(), 32);

    let status = Command::new("node")
        .arg(&script)
        .args([
            "manifest",
            "-version",
            "2.1.0",
            "-notes-file",
            notes.to_str().unwrap(),
            "-engines",
            engines.to_str().unwrap(),
            "-o",
            manifest_path.to_str().unwrap(),
            "-base-url",
            "https://github.com/D0bby999/anyprofile/releases/download/v2.1.0",
            &format!("darwin-arm64={}", dummy_zip.display()),
        ])
        .env("UPDATE_SIGNING_KEY", &seed_b64)
        .status()
        .unwrap();
    assert!(status.success());

    let raw_manifest = std::fs::read(&manifest_path).unwrap();
    let manifest: updater::Manifest = serde_json::from_slice(&raw_manifest).unwrap();
    assert_eq!(manifest.version, "2.1.0");
    assert_eq!(manifest.notes, "Release 2.1.0 notes");

    let asset = manifest.assets.get("darwin-arm64").expect("darwin-arm64 asset");
    updater::verify_asset_sig_with_key(
        &pub_bytes,
        &manifest.version,
        "darwin-arm64",
        &asset.sha256,
        &asset.sig,
    )
    .expect("Rust updater must verify asset signature produced by sign-release.mjs");

    let raw_engines = manifest.engines.as_ref().expect("engines field").get().as_bytes();
    let parsed_engines =
        updater::verify_engines_with_key(&pub_bytes, raw_engines, &manifest.engines_sig)
            .expect("Rust updater must verify enginesSig produced by sign-release.mjs");
    assert!(parsed_engines.as_array().is_some_and(|a| !a.is_empty()));
}

#[tokio::test]
async fn live_sandbox_vault_api_mcp_browser_snapshot_and_backup() {
    let tmp = tempdir().unwrap();
    let dirs = Dirs::new(tmp.path());
    dirs.ensure().unwrap();
    let store = Arc::new(Store::open(dirs.db(), dirs.backups()).unwrap());
    let vault = Arc::new(Vault::new(dirs.vault(), MemorySecretStore::new()));
    vault.unlock().unwrap();

    // Symlink installed host AnyBrowser engine read-only into sandbox if present on this machine.
    #[cfg(unix)]
    let has_real_browser = if let Some(cfg_dir) = dirs::config_dir() {
        let host_anybrowser = cfg_dir.join("AnyProfile/engines/anybrowser");
        if host_anybrowser.exists() {
            let _ = std::os::unix::fs::symlink(&host_anybrowser, dirs.engines().join("anybrowser"));
            true
        } else {
            false
        }
    } else {
        false
    };
    #[cfg(not(unix))]
    let has_real_browser = false;

    let svc = CoreService::new(store, vault, dirs.clone(), "2.1.0", None, None);
    let token = svc.ensure_api_token().unwrap();
    let api = ApiServer::start(Arc::clone(&svc), 0, &token, None)
        .await
        .unwrap();

    let base = format!("http://127.0.0.1:{}", api.port);
    let client = reqwest::Client::new();

    // 1. Authenticated profile creation + account secret in real AES-256-GCM Vault.
    let prof = svc
        .create_profile(&NewProfile {
            name: "ReleaseE2E".into(),
            ..Default::default()
        })
        .unwrap();
    svc.set_account_password(&prof.id, "github", "E2E-Secret-Pass-42")
        .unwrap();

    let list_res: serde_json::Value = client
        .get(format!("{base}/v1/profiles"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(list_res.as_array().map(|a| a.len()), Some(1));

    // 2. MCP tools/call list_profiles returns the profile.
    let mcp_res: serde_json::Value = client
        .post(format!("{base}/mcp"))
        .bearer_auth(&token)
        .json(&serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "list_profiles", "arguments": {} }
        }))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert!(mcp_res["result"].is_object());

    // 3. If real AnyBrowser is installed on host, launch headless via REST /v1/profiles/{id}/start, verify running, and stop cleanly.
    if has_real_browser {
        let start_resp = client
            .post(format!("{base}/v1/profiles/{}/start", prof.id))
            .bearer_auth(&token)
            .json(&serde_json::json!({ "headless": true }))
            .send()
            .await
            .unwrap();
        assert!(
            start_resp.status().is_success(),
            "real AnyBrowser headless launch failed: {} {}",
            start_resp.status(),
            start_resp.text().await.unwrap_or_default()
        );
        let running_ids: Vec<String> = svc
            .launcher
            .running_infos()
            .into_iter()
            .map(|r| r.profile_id)
            .collect();
        assert!(running_ids.contains(&prof.id));

        // Exercise real headless Chromium MCP automation tools end-to-end on a self-contained data: page.
        let mcp_call = |name: &str, arguments: serde_json::Value| {
            let client = client.clone();
            let base = base.clone();
            let token = token.clone();
            let name = name.to_string();
            async move {
                let res: serde_json::Value = client
                    .post(format!("{base}/mcp"))
                    .bearer_auth(&token)
                    .json(&serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 99,
                        "method": "tools/call",
                        "params": { "name": name, "arguments": arguments }
                    }))
                    .send()
                    .await
                    .unwrap()
                    .json()
                    .await
                    .unwrap();
                assert!(
                    !res["result"]["isError"].as_bool().unwrap_or(false),
                    "MCP tool {name} returned error: {res}"
                );
                res["result"]["content"][0]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            }
        };

        let html = "data:text/html,<html><head><title>MCPTest</title></head><body><h1>Hello AnyProfile</h1><input id='u' name='user'/><select id='plan'><option value='free'>Free</option><option value='pro'>Pro</option></select><button id='go' onclick=\"document.getElementById('out').textContent=document.getElementById('u').value+':'+document.getElementById('plan').value\">Apply Now</button><div id='out'>idle</div></body></html>";
        mcp_call("navigate", serde_json::json!({"profile": prof.id, "url": html})).await;
        mcp_call("wait_for", serde_json::json!({"profile": prof.id, "text": "Hello AnyProfile", "timeout_ms": 5000})).await;
        let snap_txt = mcp_call("snapshot", serde_json::json!({"profile": prof.id, "mode": "interactive"})).await;
        assert!(snap_txt.contains("Apply Now"), "snapshot missing button: {snap_txt}");
        let found = mcp_call("find", serde_json::json!({"profile": prof.id, "text": "Apply Now"})).await;
        assert!(found.contains("Apply Now"), "find missing button: {found}");
        mcp_call("fill_form", serde_json::json!({"profile": prof.id, "fields": {"#u": "dobby"}})).await;
        mcp_call("select_option", serde_json::json!({"profile": prof.id, "selector": "#plan", "value": "pro"})).await;
        mcp_call("click_text", serde_json::json!({"profile": prof.id, "text": "Apply Now"})).await;
        let page_txt = mcp_call("read_page", serde_json::json!({"profile": prof.id})).await;
        assert!(page_txt.contains("dobby:pro"), "read_page did not reflect click result: {page_txt}");
        let extracted = mcp_call("extract", serde_json::json!({"profile": prof.id, "selector": "#out"})).await;
        assert!(extracted.contains("dobby:pro"), "extract mismatch: {extracted}");
        let cap = mcp_call("captcha_check", serde_json::json!({"profile": prof.id})).await;
        assert!(cap.contains("\"detected\": false") || cap.contains("\"detected\":false"), "unexpected captcha: {cap}");
        mcp_call("scroll", serde_json::json!({"profile": prof.id, "direction": "down", "amount": 200})).await;

        // Ensure profile stops cleanly and releases its process.
        let stop_resp = client
            .post(format!("{base}/v1/profiles/{}/stop", prof.id))
            .bearer_auth(&token)
            .send()
            .await
            .unwrap();
        assert!(stop_resp.status().is_success());
        let after_stop = svc.launcher.running_infos();
        assert!(after_stop.is_empty(), "browser should be stopped");

        // Take real APSNAP1 snapshot of the generated Chromium user-data-dir.
        let snap = svc.take_snapshot(&prof.id, "manual").unwrap();
        assert!(snap.bytes > 0);
        svc.restore_snapshot(snap.id).unwrap();
    }

    // 4. Encrypted APBACKUP1 export + import into a brand-new Vault & DB.
    let bak = tmp.path().join("release-e2e.apbackup");
    let exp = svc.export_backup(&bak, "ReleaseTestPass123!").unwrap();
    assert_eq!(exp.profiles, 1);
    assert_eq!(exp.accounts, 1);

    let tmp2 = tempdir().unwrap();
    let dirs2 = Dirs::new(tmp2.path());
    dirs2.ensure().unwrap();
    let store2 = Arc::new(Store::open(dirs2.db(), dirs2.backups()).unwrap());
    let vault2 = Arc::new(Vault::new(dirs2.vault(), MemorySecretStore::new()));
    vault2.unlock().unwrap();
    let svc2 = CoreService::new(store2, vault2, dirs2, "2.1.0", None, None);
    let imp = svc2.import_backup(&bak, "ReleaseTestPass123!").unwrap();
    assert_eq!(imp.profiles, 1);
    assert_eq!(
        svc2.get_account_password(&prof.id, "github").unwrap(),
        "E2E-Secret-Pass-42"
    );

    api.shutdown().await;
}
