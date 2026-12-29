// SPDX-License-Identifier: AGPL-3.0-or-later

//! Extended CoreService operations: accounts, cookies, backups, storage cleanup,
//! APK host/store/launch, Mobile AFK/sync/macros/PlayProtect, Media, Pro, and Updater.

use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use browser_engine::cookies;
use mobile_engine::apk;
use mobile_engine::types::{Device, ViewInputEvent};
use native_bridge::{disk, fs_cow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use storage_core::error::StorageError;
use storage_core::secrets::{SERVICE_ACCOUNT_PASSWORD, SERVICE_PROXY, SERVICE_TOTP};
use storage_core::store::{MobileAPK, MobileDevice, Profile, ProfileFilter};

use crate::CoreService;
use crate::dto::*;
use crate::pro;
use crate::service::{APK_ACCOUNT_CPUS, APK_ACCOUNT_RAM_MB};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroStep {
    pub kind: String,
    pub delay_ms: u64,
    #[serde(default)]
    pub rx: f64,
    #[serde(default)]
    pub ry: f64,
    #[serde(default)]
    pub dy: f64,
    #[serde(default)]
    pub code: i32,
    #[serde(default)]
    pub down: bool,
    #[serde(default)]
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroScript {
    pub id: String,
    pub name: String,
    pub device_id: String,
    pub created_at: String,
    #[serde(default)]
    pub steps: Vec<MacroStep>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkMobileResult {
    pub ok: usize,
    pub failed: usize,
    #[serde(default)]
    pub errors: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactDiskResult {
    pub before_bytes: i64,
    pub after_bytes: i64,
    pub freed_bytes: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResult {
    pub path: String,
    pub profiles: usize,
    pub proxies: usize,
    pub bytes: u64,
}

impl CoreService {
    // --- Accounts & Cookies & Web Profile Helpers ---

    pub fn get_account_password(&self, profile_id: &str, site_id: &str) -> Result<String, String> {
        let acc = self
            .store
            .account(profile_id, site_id)
            .map_err(|e| e.to_string())?;
        let raw = self
            .secrets
            .get(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key)
            .map_err(|e| e.to_string())?;
        String::from_utf8(raw).map_err(|e| e.to_string())
    }

    pub fn clear_account_password(&self, profile_id: &str, site_id: &str) -> Result<(), String> {
        let mut acc = self
            .store
            .account(profile_id, site_id)
            .map_err(|e| e.to_string())?;
        let _ = self
            .secrets
            .delete(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key);
        acc.has_password = false;
        self.store
            .save_account(profile_id, &acc)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn clear_totp(&self, profile_id: &str, site_id: &str) -> Result<(), String> {
        let mut acc = self
            .store
            .account(profile_id, site_id)
            .map_err(|e| e.to_string())?;
        let _ = self.secrets.delete(SERVICE_TOTP, &acc.secret_key);
        acc.has_totp = false;
        self.store
            .save_account(profile_id, &acc)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn forget_account(&self, profile_id: &str, site_id: &str) -> Result<(), String> {
        if let Ok(acc) = self.store.account(profile_id, site_id) {
            let _ = self
                .secrets
                .delete(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key);
            let _ = self.secrets.delete(SERVICE_TOTP, &acc.secret_key);
        }
        self.store
            .delete_account(profile_id, site_id)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub async fn export_cookies(&self, profile_id: &str, dst: &Path) -> Result<usize, String> {
        let conn = self.launcher.pipe(profile_id).ok_or_else(|| {
            "open this profile first to export live browser cookies".to_string()
        })?;
        // Browser-level CDP pipe supports Storage.getCookies directly on session "".
        let resp = match conn
            .call("", "Storage.getCookies", Some(json!({})), Duration::from_secs(15))
            .await
        {
            Ok(v) => v,
            Err(_) => conn
                .call("", "Network.getAllCookies", Some(json!({})), Duration::from_secs(15))
                .await
                .map_err(|e| format!("CDP cookies export: {e}"))?,
        };
        let list = resp
            .get("cookies")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let body = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
        fs::write(dst, body).map_err(|e| e.to_string())?;
        Ok(list.len())
    }

    pub async fn import_cookies_file(&self, profile_id: &str, src: &Path) -> Result<CookieImport, String> {
        let raw = fs::read(src).map_err(|e| e.to_string())?;
        let (cs, skipped) = cookies::parse(&raw)?;
        let domains = cookies::top_domains(&cs, 5);
        let conn = self.launcher.pipe(profile_id).ok_or_else(|| {
            "open this profile first to import cookies into the browser".to_string()
        })?;
        let cdp_cookies: Vec<Value> = cs
            .iter()
            .map(|c| {
                let mut m = serde_json::Map::new();
                m.insert("name".into(), json!(c.name));
                m.insert("value".into(), json!(c.value));
                m.insert("domain".into(), json!(c.domain));
                m.insert("path".into(), json!(if c.path.is_empty() { "/" } else { &c.path }));
                m.insert("secure".into(), json!(c.secure));
                m.insert("httpOnly".into(), json!(c.http_only));
                if c.expires > 0.0 {
                    m.insert("expires".into(), json!(c.expires));
                }
                if !c.same_site.is_empty() {
                    m.insert("sameSite".into(), json!(c.same_site));
                }
                Value::Object(m)
            })
            .collect();
        let params = json!({"cookies": cdp_cookies});
        if conn
            .call("", "Storage.setCookies", Some(params.clone()), Duration::from_secs(15))
            .await
            .is_err()
        {
            conn.call("", "Network.setCookies", Some(params), Duration::from_secs(15))
                .await
                .map_err(|e| format!("CDP cookies import: {e}"))?;
        }
        self.notify("profiles");
        Ok(CookieImport {
            imported: cs.len(),
            skipped,
            domains,
        })
    }

    pub async fn match_exit(&self, profile_id: &str) -> Result<(), String> {
        let mut prof = self
            .store
            .get_profile(profile_id)
            .map_err(|e| e.to_string())?;
        if prof.proxy_id.is_empty() {
            return Err("profile has no proxy assigned".into());
        }
        let px = self.check_proxy(&prof.proxy_id).await?;
        if !px.timezone.is_empty() {
            prof.timezone = px.timezone;
        }
        if !px.country.is_empty() {
            let lang = match px.country.to_ascii_uppercase().as_str() {
                "VN" => "vi-VN,vi,en-US,en",
                "JP" => "ja-JP,ja,en-US,en",
                "DE" => "de-DE,de,en-US,en",
                "GB" => "en-GB,en",
                "FR" => "fr-FR,fr,en-US,en",
                _ => "en-US,en",
            };
            prof.languages = lang.into();
        }
        self.store
            .update_profile(&prof)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn duplicate_profile_full(&self, inp: &DuplicateInput) -> Result<Vec<Profile>, String> {
        let src = self
            .store
            .get_profile(&inp.source_id)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let n = inp.count.max(1);
        for i in 0..n {
            let name = if !inp.name.is_empty() && n == 1 {
                inp.name.clone()
            } else {
                format!("{} (copy {})", src.name, i + 1)
            };
            let created = self.create_profile(&NewProfile {
                name,
                engine: src.engine.clone(),
                proxy_id: src.proxy_id.clone(),
                timezone: src.timezone.clone(),
                languages: src.languages.clone(),
                ui_locale: src.ui_locale.clone(),
                sites: src.sites.clone(),
                start_url: src.start_url.clone(),
                notes: src.notes.clone(),
                tags: src.tags.clone(),
                folder_id: src.folder_id.clone(),
                persona_id: src.persona_id.clone(),
            })?;
            for ext_id in &src.extensions {
                let _ = self.store.set_profile_extension(&created.id, ext_id, true);
            }
            if inp.copy_data {
                let src_dir = self.dirs.profile(&src.id);
                let dst_dir = self.dirs.profile(&created.id);
                let _ = fs_cow::clone_dir(&src_dir, &dst_dir);
            }
            out.push(created);
        }
        self.notify("profiles");
        Ok(out)
    }

    // --- Storage Cleanup, Snapshots, Backups, Updates ---

    pub fn delete_snapshot_and_file(&self, snap_id: i64) -> Result<(), String> {
        if let Ok(snap) = self.store.get_snapshot(snap_id) {
            let file = self.dirs.profile_snapshots(&snap.profile_id).join(&snap.file);
            let _ = fs::remove_file(file);
        }
        self.store
            .delete_snapshot(snap_id)
            .map_err(|e| e.to_string())?;
        self.notify("snapshots");
        Ok(())
    }

    pub fn delete_all_snapshots(&self) -> Result<(), String> {
        let profiles = self
            .store
            .list_profiles(&ProfileFilter::default())
            .unwrap_or_default();
        for p in profiles {
            for s in self.store.snapshots(&p.id).unwrap_or_default() {
                let _ = fs::remove_file(self.dirs.profile_snapshots(&p.id).join(&s.file));
                let _ = self.store.delete_snapshot(s.id);
            }
        }
        let snaps_root = self.dirs.root.join("snapshots");
        if snaps_root.exists() {
            let _ = fs::remove_dir_all(&snaps_root);
            let _ = fs::create_dir_all(&snaps_root);
        }
        self.notify("snapshots");
        Ok(())
    }

    pub fn clear_cache(&self) -> Result<i64, String> {
        let mut freed = 0i64;
        if let Ok(entries) = fs::read_dir(self.dirs.profiles()) {
            for e in entries.flatten() {
                let p = e.path();
                for sub in ["Default/Cache", "Default/Code Cache", "Default/GPUCache", "ShaderCache"] {
                    let target = p.join(sub);
                    if target.exists() {
                        freed += disk::unique_dir_size(&[target.as_path()]);
                        let _ = fs::remove_dir_all(&target);
                    }
                }
            }
        }
        self.notify("storage");
        Ok(freed)
    }

    pub fn clear_uploads(&self) -> Result<i64, String> {
        let dir = self.dirs.uploads();
        let freed = disk::unique_dir_size(&[dir.as_path()]);
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        let _ = fs::create_dir_all(&dir);
        self.notify("storage");
        Ok(freed)
    }

    pub fn delete_orphans(&self, names: &[String]) -> Result<(), String> {
        let root = self.dirs.profiles();
        for name in names {
            if name.is_empty() || name.contains(['/', '\\']) || name == "." || name == ".." {
                continue;
            }
            let target = root.join(name);
            if target.exists() {
                fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
            }
        }
        self.notify("storage");
        Ok(())
    }

    pub fn export_backup(&self, dst: &Path) -> Result<BackupResult, String> {
        // Flush WAL frames into the main DB file before archiving so backup is self-contained.
        self.store.checkpoint_wal().map_err(|e| e.to_string())?;

        let file = fs::File::create(dst).map_err(|e| e.to_string())?;
        let mut zip = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        let db_bytes = fs::read(self.dirs.db()).map_err(|e| e.to_string())?;
        zip.start_file("anyprofile.db", opts)
            .map_err(|e| e.to_string())?;
        zip.write_all(&db_bytes).map_err(|e| e.to_string())?;

        // Export portable vault entries (proxy passwords, account passwords, TOTP keys) so restore works across machines.
        let mut secret_entries: Vec<Value> = Vec::new();
        for px in self.store.list_proxies().unwrap_or_default() {
            if let Ok(raw) = self.secrets.get(SERVICE_PROXY, &px.id) {
                secret_entries.push(json!({
                    "service": SERVICE_PROXY,
                    "account": px.id,
                    "data": B64.encode(raw),
                }));
            }
        }
        for prof in self
            .store
            .list_profiles(&ProfileFilter::default())
            .unwrap_or_default()
        {
            for site_id in &prof.sites {
                if let Ok(acc) = self.store.account(&prof.id, site_id) {
                    if acc.has_password
                        && let Ok(raw) = self.secrets.get(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key)
                    {
                        secret_entries.push(json!({
                            "service": SERVICE_ACCOUNT_PASSWORD,
                            "account": acc.secret_key,
                            "data": B64.encode(raw),
                        }));
                    }
                    if acc.has_totp
                        && let Ok(raw) = self.secrets.get(SERVICE_TOTP, &acc.secret_key)
                    {
                        secret_entries.push(json!({
                            "service": SERVICE_TOTP,
                            "account": acc.secret_key,
                            "data": B64.encode(raw),
                        }));
                    }
                }
            }
        }
        let sec_json = serde_json::to_vec(&secret_entries).map_err(|e| e.to_string())?;
        zip.start_file("secrets-portable.json", opts)
            .map_err(|e| e.to_string())?;
        zip.write_all(&sec_json).map_err(|e| e.to_string())?;
        zip.finish().map_err(|e| e.to_string())?;

        let bytes = fs::metadata(dst).map(|m| m.len()).unwrap_or(0);
        let profiles = self.store.profile_count().unwrap_or(0) as usize;
        let proxies = self.store.list_proxies().map(|v| v.len()).unwrap_or(0);
        Ok(BackupResult {
            path: dst.to_string_lossy().into_owned(),
            profiles,
            proxies,
            bytes,
        })
    }

    pub fn import_backup(&self, src: &Path) -> Result<BackupResult, String> {
        let f = fs::File::open(src).map_err(|e| e.to_string())?;
        let mut archive =
            zip::ZipArchive::new(f).map_err(|e| format!("invalid backup zip: {e}"))?;
        let mut db_tmp = self
            .dirs
            .backups()
            .join(format!("import-{}.db", Self::random_id()));
        let mut found_db = false;
        let mut portable_secrets: Vec<Value> = Vec::new();
        for i in 0..archive.len() {
            let mut entry = archive.by_index(i).map_err(|e| e.to_string())?;
            if entry.name() == "anyprofile.db" {
                let mut out = fs::File::create(&db_tmp).map_err(|e| e.to_string())?;
                std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
                found_db = true;
            } else if entry.name() == "secrets-portable.json" {
                let mut raw = Vec::new();
                std::io::copy(&mut entry, &mut raw).map_err(|e| e.to_string())?;
                if let Ok(list) = serde_json::from_slice::<Vec<Value>>(&raw) {
                    portable_secrets = list;
                }
            }
        }
        if !found_db {
            return Err("backup archive does not contain anyprofile.db".into());
        }
        let report = self
            .store
            .merge(&db_tmp, Some(|_: &storage_core::store::MergeResult| Ok(())))
            .map_err(|e| e.to_string())?;
        let _ = fs::remove_file(&mut db_tmp);
        for item in portable_secrets {
            if let (Some(svc), Some(acct), Some(b64)) = (
                item.get("service").and_then(Value::as_str),
                item.get("account").and_then(Value::as_str),
                item.get("data").and_then(Value::as_str),
            ) && let Ok(bytes) = B64.decode(b64)
            {
                let _ = self.secrets.set(svc, acct, &bytes);
            }
        }
        self.notify("profiles");
        self.notify("proxies");
        Ok(BackupResult {
            path: src.to_string_lossy().into_owned(),
            profiles: report.profiles.len(),
            proxies: report.proxies.len(),
            bytes: fs::metadata(src).map(|m| m.len()).unwrap_or(0),
        })
    }

    pub async fn check_update_live(&self) -> UpdateStatus {
        let auto = self.store.get_setting("update_auto").unwrap_or_default() != "0";
        let now = chrono::Utc::now().to_rfc3339();
        let Ok(client) = reqwest::Client::builder()
            .user_agent(format!("AnyProfile/{}", self.version))
            .timeout(Duration::from_secs(10))
            .build()
        else {
            return self.update_status();
        };
        let url = "https://api.github.com/repos/D0bby999/anyprofile/releases/latest";
        match client.get(url).send().await {
            Ok(resp) if resp.status().is_success() => {
                if let Ok(v) = resp.json::<Value>().await {
                    let tag = v
                        .get("tag_name")
                        .and_then(Value::as_str)
                        .unwrap_or(&self.version)
                        .trim_start_matches('v')
                        .to_string();
                    let notes = v
                        .get("body")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string();
                    let available = !tag.is_empty() && tag != self.version;
                    return UpdateStatus {
                        current: self.version.clone(),
                        latest: tag,
                        available,
                        auto,
                        notes,
                        checked_at: now,
                        error: String::new(),
                    };
                }
            }
            Ok(resp) => {
                return UpdateStatus {
                    current: self.version.clone(),
                    latest: self.version.clone(),
                    available: false,
                    auto,
                    notes: String::new(),
                    checked_at: now,
                    error: format!("GitHub releases returned HTTP {}", resp.status()),
                };
            }
            Err(e) => {
                return UpdateStatus {
                    current: self.version.clone(),
                    latest: self.version.clone(),
                    available: false,
                    auto,
                    notes: String::new(),
                    checked_at: now,
                    error: e.to_string(),
                };
            }
        }
        self.update_status()
    }

    pub fn remove_engine_version(&self, engine_id: &str, version: &str) -> Result<(), String> {
        if version.is_empty() || version.contains(['/', '\\']) || version == "." || version == ".." {
            return Err("invalid engine version".into());
        }
        let dir = self.dirs.engines().join(engine_id).join(version);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        self.notify("engines");
        Ok(())
    }

    // --- Pro Licensing ---

    pub fn pro_status(&self) -> ProStatus {
        pro::read_status(&self.secrets)
    }

    pub fn install_id(&self) -> String {
        if let Ok(id) = self.store.get_setting("install_id")
            && !id.is_empty()
        {
            return id;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let _ = self.store.set_setting("install_id", &id);
        id
    }

    pub async fn pro_activate(&self, key: &str) -> Result<ProStatus, String> {
        let st = pro::activate_key(&self.secrets, &self.install_id(), key, &self.version).await?;
        self.notify("pro");
        Ok(st)
    }

    pub async fn pro_redeem_gift(&self, code: &str) -> Result<ProStatus, String> {
        let st = pro::redeem_gift(&self.secrets, &self.install_id(), code, &self.version).await?;
        self.notify("pro");
        Ok(st)
    }

    pub fn pro_deactivate(&self) -> Result<(), String> {
        pro::deactivate(&self.secrets)?;
        self.notify("pro");
        Ok(())
    }

    pub async fn pro_account_status(&self) -> ProAccountStatus {
        pro::account_status(&self.secrets).await
    }

    pub fn pro_account_sign_out(&self) {
        pro::sign_out_account(&self.secrets);
        self.notify("pro");
    }

    // --- APK Host, Launch, Store, Accounts ---

    pub fn apk_host_config(&self) -> Value {
        let ram_mb = self
            .store
            .get_setting("apk_host_ram_mb")
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(APK_ACCOUNT_RAM_MB);
        let cpus = self
            .store
            .get_setting("apk_host_cpus")
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(APK_ACCOUNT_CPUS);
        let with_gms = self.store.get_setting("apk_host_with_gms").unwrap_or_default() != "0";
        json!({
            "ramMb": ram_mb,
            "cpus": cpus,
            "withGms": with_gms,
        })
    }

    pub fn update_apk_host_config(&self, cfg: &Value) -> Result<Value, String> {
        let ram_opt = cfg.get("ramMb").and_then(Value::as_i64).filter(|&v| v >= 1024);
        let cpus_opt = cfg.get("cpus").and_then(Value::as_i64).filter(|&v| v >= 1);
        let gms_opt = cfg.get("withGms").and_then(Value::as_bool);
        if let Some(ram) = ram_opt {
            self.store
                .set_setting("apk_host_ram_mb", &ram.to_string())
                .map_err(|e| e.to_string())?;
        }
        if let Some(cpus) = cpus_opt {
            self.store
                .set_setting("apk_host_cpus", &cpus.to_string())
                .map_err(|e| e.to_string())?;
        }
        if let Some(gms) = gms_opt {
            self.store
                .set_setting("apk_host_with_gms", if gms { "1" } else { "0" })
                .map_err(|e| e.to_string())?;
        }
        // Apply updated RAM/CPU/GMS directly onto the persisted APK Host VM row.
        if let Some(host_id) = self.apk_host_device_id()
            && let Ok(mut host) = self.store.get_mobile_device(&host_id)
        {
            if let Some(ram) = ram_opt {
                host.ram_mb = ram as i32;
            }
            if let Some(cpus) = cpus_opt {
                host.cpus = cpus as i32;
            }
            if let Some(gms) = gms_opt {
                host.with_gms = gms;
            }
            let _ = self.store.update_mobile_device(&host);
        }
        self.notify("apk");
        self.notify("mobile");
        Ok(self.apk_host_config())
    }

    pub fn apk_host_device_id(&self) -> Option<String> {
        let devices = self
            .store
            .list_mobile_devices(&ProfileFilter::default())
            .unwrap_or_default();
        devices
            .iter()
            .find(|d| d.name == "APK Runner" || d.name == "APK Host")
            .or_else(|| devices.iter().find(|d| !d.apk_package.is_empty()))
            .map(|d| d.id.clone())
    }

    pub fn apk_host_status(&self) -> Value {
        let cfg = self.apk_host_config();
        let host_id = self.apk_host_device_id();
        let running = self.avo.running_devices();
        let state = host_id
            .as_deref()
            .and_then(|id| running.iter().find(|r| r.device_id == id))
            .map(|r| r.state.clone())
            .unwrap_or_else(|| "stopped".into());
        let disk_bytes = host_id
            .as_deref()
            .map(|id| disk::unique_dir_size(&[self.dirs.mobile_device(id).as_path()]))
            .unwrap_or(0);
        json!({
            "state": state,
            "deviceId": host_id.unwrap_or_default(),
            "ramMb": cfg["ramMb"],
            "cpus": cfg["cpus"],
            "withGms": cfg["withGms"],
            "diskBytes": disk_bytes,
        })
    }

    pub async fn launch_apk(&self, pkg: &str, device_id: &str) -> Result<(), String> {
        let apk_rec = self
            .store
            .get_mobile_apk(pkg)
            .map_err(|e| e.to_string())?;
        let target_id = if !device_id.is_empty() {
            device_id.to_string()
        } else if !apk_rec.device_id.is_empty() {
            apk_rec.device_id.clone()
        } else if let Some(existing) = self.apk_host_device_id() {
            existing
        } else {
            let cfg = self.apk_host_config();
            let with_gms = cfg.get("withGms").and_then(Value::as_bool).unwrap_or(true);
            let mut host = Self::apk_account_profile(pkg, "APK Host", with_gms);
            if let Some(ram) = cfg.get("ramMb").and_then(Value::as_i64) {
                host.ram_mb = ram as i32;
            }
            if let Some(cpus) = cfg.get("cpus").and_then(Value::as_i64) {
                host.cpus = cpus as i32;
            }
            self.store
                .create_mobile_device(&mut host)
                .map_err(|e| e.to_string())?;
            host.id
        };

        if !self.avo.is_running_or_starting(&target_id) {
            self.start_mobile_device(&target_id).await?;
        }
        let dev_rec = self
            .store
            .get_mobile_device(&target_id)
            .map_err(|e| e.to_string())?;
        let mut dev = Device::from(&dev_rec);
        dev.apk_package = pkg.to_string();
        dev.orientation = apk_rec.orientation.clone();
        dev.android_id = apk_rec.android_id.clone();

        if let Some(adb) = self.avo.adb_for(&target_id) {
            adb.wait_boot(Duration::from_secs(90)).await?;
            let installed = adb
                .shell(&format!("pm path {pkg}"), Duration::from_secs(8))
                .await
                .unwrap_or_default();
            if installed.trim().is_empty() && !apk_rec.file_path.is_empty() && Path::new(&apk_rec.file_path).exists() {
                adb.install(Path::new(&apk_rec.file_path)).await?;
            }
            if !apk_rec.launch_activity.is_empty() {
                let _ = adb
                    .shell(
                        &format!("am start -n {pkg}/{}", apk_rec.launch_activity),
                        Duration::from_secs(10),
                    )
                    .await;
            } else {
                let _ = adb
                    .shell(
                        &format!("monkey -p {pkg} -c android.intent.category.LAUNCHER 1"),
                        Duration::from_secs(10),
                    )
                    .await;
            }
        }
        let _ = self.avo.show_window(&dev).await;
        self.notify("apk");
        self.notify("mobile");
        Ok(())
    }

    pub async fn close_apk(&self, pkg: &str, stop_host: bool) -> Result<(), String> {
        let accounts = self.list_apk_accounts(pkg)?;
        for acc in accounts {
            if let Some(adb) = self.avo.adb_for(&acc.device.id) {
                let _ = adb
                    .shell(&format!("am force-stop {pkg}"), Duration::from_secs(5))
                    .await;
            }
            if stop_host {
                let _ = self.stop_mobile_device(&acc.device.id).await;
            }
        }
        if stop_host
            && let Some(host_id) = self.apk_host_device_id()
        {
            let _ = self.stop_mobile_device(&host_id).await;
        }
        self.notify("apk");
        Ok(())
    }

    pub async fn stop_apk_host(&self) -> Result<(), String> {
        let running = self.avo.running_devices();
        for r in running {
            if let Ok(d) = self.store.get_mobile_device(&r.device_id)
                && (d.name == "APK Host" || !d.apk_package.is_empty())
            {
                let _ = self.stop_mobile_device(&d.id).await;
            }
        }
        self.notify("apk");
        self.notify("mobile");
        Ok(())
    }

    pub fn list_trashed_apk_accounts(&self) -> Result<Vec<ApkAccountRow>, String> {
        let rows = self.list_mobile_devices(&ProfileFilter {
            trashed: true,
            ..Default::default()
        })?;
        Ok(rows
            .into_iter()
            .filter(|r| !r.device.apk_package.is_empty())
            .map(|r| ApkAccountRow {
                apk_package: r.device.apk_package.clone(),
                device: r.device,
                state: r.state,
                pid: r.pid,
                adb_port: r.adb_port,
                proxy_label: r.proxy_label,
                proxy_country: r.proxy_country,
            })
            .collect())
    }

    pub async fn clear_apk_storage(&self, pkg: &str, data: bool) -> Result<(), String> {
        let cmd = if data {
            format!("pm clear {pkg}")
        } else {
            format!("rm -rf /data/data/{pkg}/cache /sdcard/Android/data/{pkg}/cache")
        };
        for acc in self.list_apk_accounts(pkg)? {
            if let Some(adb) = self.avo.adb_for(&acc.device.id) {
                let _ = adb.shell(&cmd, Duration::from_secs(10)).await;
            }
        }
        Ok(())
    }

    pub fn create_apk_shortcut(&self, pkg: &str) -> Result<String, String> {
        let rec = self
            .store
            .get_mobile_apk(pkg)
            .map_err(|e| e.to_string())?;
        let name = if rec.label.is_empty() { pkg } else { &rec.label };
        let safe_name: String = name
            .chars()
            .map(|c| if c.is_alphanumeric() || c == ' ' || c == '-' { c } else { '_' })
            .collect();
        let desktop = dirs::desktop_dir().unwrap_or_else(|| self.dirs.root.clone());
        let app_dir = desktop.join(format!("{safe_name}.command"));
        let script = format!(
            "#!/bin/bash\nopen -a AnyProfile --args --launch-apk {}\n",
            pkg
        );
        fs::write(&app_dir, script).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&app_dir, fs::Permissions::from_mode(0o755));
        }
        Ok(app_dir.to_string_lossy().into_owned())
    }

    pub async fn download_apk_from_url(&self, url: &str, name: &str) -> Result<apk::InspectResult, String> {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(url)
            .send()
            .await
            .map_err(|e| format!("download apk: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("download apk failed: HTTP {}", resp.status()));
        }
        let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
        let dir = self.dirs.root.join("apks");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let fname = if name.trim().is_empty() {
            format!("download-{}.apk", Self::random_id())
        } else {
            format!("{}.apk", name.trim().replace('/', "_"))
        };
        let path = dir.join(fname);
        fs::write(&path, &bytes).map_err(|e| e.to_string())?;
        apk::inspect_file(&path)
    }

    pub async fn list_uncataloged_apks(&self, device_id: &str) -> Result<Vec<Value>, String> {
        let Some(adb) = self.avo.adb_for(device_id) else {
            return Ok(Vec::new());
        };
        let out = adb
            .shell("pm list packages -3", Duration::from_secs(10))
            .await?;
        let cataloged: std::collections::HashSet<String> = self
            .store
            .list_mobile_apks()
            .unwrap_or_default()
            .into_iter()
            .map(|a| a.package)
            .collect();
        let mut res = Vec::new();
        for line in out.lines() {
            if let Some(pkg) = line.trim().strip_prefix("package:")
                && !cataloged.contains(pkg)
            {
                res.push(json!({
                    "package": pkg,
                    "label": pkg,
                    "deviceId": device_id,
                }));
            }
        }
        Ok(res)
    }

    pub async fn import_installed_apk(&self, pkg: &str, device_id: &str) -> Result<MobileAPK, String> {
        let mut rec = MobileAPK {
            package: pkg.to_string(),
            label: pkg.to_string(),
            device_id: device_id.to_string(),
            ..Default::default()
        };
        self.store
            .upsert_mobile_apk(&mut rec)
            .map_err(|e| e.to_string())?;
        self.notify("apk");
        Ok(rec)
    }

    // --- Mobile Operations (AFK, Rotate, Screenshot, Clone, Backup, Sync, Macro, GPS, PlayProtect) ---

    pub async fn update_mobile_device_full(&self, d: &MobileDevice) -> Result<(), String> {
        let prev = self.store.get_mobile_device(&d.id).ok();
        self.store
            .update_mobile_device(d)
            .map_err(|e| e.to_string())?;
        if prev.as_ref().map(|p| p.proxy_id.as_str()) != Some(d.proxy_id.as_str()) {
            let upstream = self.resolve_mobile_upstream(&d.proxy_id)?;
            let _ = self.avo.set_upstream(&d.id, upstream);
        }
        self.notify("mobile");
        Ok(())
    }

    pub(crate) fn resolve_mobile_upstream(
        &self,
        proxy_id: &str,
    ) -> Result<Option<browser_engine::netproxy::Upstream>, String> {
        if proxy_id.is_empty() {
            return Ok(None);
        }
        let px = self
            .store
            .get_proxy(proxy_id)
            .map_err(|e| e.to_string())?;
        let pass = match self.secrets.get(SERVICE_PROXY, &px.id) {
            Ok(b) => String::from_utf8(b).map_err(|e| format!("invalid proxy password utf8: {e}"))?,
            Err(StorageError::SecretNotFound) => String::new(),
            Err(e) => return Err(format!("read proxy secret: {e}")),
        };
        Ok(Some(browser_engine::netproxy::Upstream {
            scheme: px.scheme,
            host: px.host,
            port: px.port as u16,
            username: px.username,
            password: pass,
        }))
    }

    pub async fn screenshot_mobile_device(&self, id: &str) -> Result<String, String> {
        let adb = self
            .avo
            .adb_for(id)
            .ok_or_else(|| format!("device {id} is not running"))?;
        let png = adb.screencap_png().await?;
        Ok(format!("data:image/png;base64,{}", B64.encode(png)))
    }

    pub async fn rotate_mobile_device(&self, id: &str) -> Result<(), String> {
        let adb = self
            .avo
            .adb_for(id)
            .ok_or_else(|| format!("device {id} is not running"))?;
        let cur = adb
            .shell("settings get system user_rotation", Duration::from_secs(4))
            .await
            .unwrap_or_default();
        let next = if cur.trim() == "1" { "portrait" } else { "landscape" };
        self.avo.set_orientation(id, next)
    }

    pub async fn set_mobile_location(&self, id: &str, lat: f64, lon: f64) -> Result<(), String> {
        if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
            return Err("invalid GPS coordinates".into());
        }
        let _ = self
            .avo
            .send_control_cmd(id, &format!("location {lat:.6} {lon:.6}"))
            .await;
        if let Some(adb) = self.avo.adb_for(id) {
            let _ = adb
                .shell(
                    &format!("cmd location providers set-test-provider-location gps --location {lat:.6},{lon:.6}"),
                    Duration::from_secs(5),
                )
                .await;
        }
        Ok(())
    }

    pub async fn reset_mobile_location_to_proxy(&self, id: &str) -> Result<String, String> {
        let dev = self
            .store
            .get_mobile_device(id)
            .map_err(|e| e.to_string())?;
        if dev.proxy_id.is_empty() {
            return Err("device has no proxy assigned".into());
        }
        let px = self
            .store
            .get_proxy(&dev.proxy_id)
            .map_err(|e| e.to_string())?;
        let (Some(lat), Some(lon)) = (px.lat, px.lon) else {
            return Err("proxy has no geolocation yet; check proxy first".into());
        };
        if lat == 0.0 && lon == 0.0 {
            return Err("proxy has no geolocation yet; check proxy first".into());
        }
        self.set_mobile_location(id, lat, lon).await?;
        Ok(format!("{lat:.4}, {lon:.4}"))
    }

    pub fn clone_mobile_device(
        &self,
        source_id: &str,
        base_name: &str,
        count: usize,
        copy_data: bool,
    ) -> Result<Vec<MobileDevice>, String> {
        let src = self
            .store
            .get_mobile_device(source_id)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let n = count.max(1);
        for i in 1..=n {
            let name = if n == 1 && !base_name.trim().is_empty() {
                base_name.trim().to_string()
            } else if !base_name.trim().is_empty() {
                format!("{} #{i}", base_name.trim())
            } else {
                format!("{} (copy {i})", src.name)
            };
            let mut dst = MobileDevice {
                id: Self::random_id(),
                name,
                driver: src.driver.clone(),
                platform: src.platform.clone(),
                proxy_id: src.proxy_id.clone(),
                ram_mb: src.ram_mb,
                cpus: src.cpus,
                preset: src.preset.clone(),
                screen_w: src.screen_w,
                screen_h: src.screen_h,
                density: src.density,
                with_gms: src.with_gms,
                identity_json: src.identity_json.clone(),
                apk_package: src.apk_package.clone(),
                image_version: src.image_version.clone(),
                notes: src.notes.clone(),
                tags: src.tags.clone(),
                ..Default::default()
            };
            self.store
                .create_mobile_device(&mut dst)
                .map_err(|e| e.to_string())?;
            if copy_data {
                let _ = self.avo.clone_instance(&src.id, &dst.id);
            }
            out.push(dst);
        }
        self.notify("mobile");
        Ok(out)
    }

    pub fn backup_mobile_device(&self, id: &str) -> Result<(), String> {
        let src = self.dirs.mobile_device(id).join("inst");
        let dst = self.dirs.mobile_device(id).join("backup");
        let _ = fs::remove_dir_all(&dst);
        fs_cow::clone_dir(&src, &dst).map_err(|e| e.to_string())?;
        let mut dev = self
            .store
            .get_mobile_device(id)
            .map_err(|e| e.to_string())?;
        dev.backed_up_at = chrono::Utc::now().to_rfc3339();
        self.store
            .update_mobile_device(&dev)
            .map_err(|e| e.to_string())?;
        self.notify("mobile");
        Ok(())
    }

    pub async fn restore_mobile_backup(&self, id: &str) -> Result<(), String> {
        if self.avo.is_running_or_starting(id) {
            self.stop_mobile_device(id).await?;
        }
        let backup = self.dirs.mobile_device(id).join("backup");
        if !backup.exists() {
            return Err("no backup exists for this device".into());
        }
        let inst = self.dirs.mobile_device(id).join("inst");
        let _ = fs::remove_dir_all(&inst);
        fs_cow::clone_dir(&backup, &inst).map_err(|e| e.to_string())?;
        self.notify("mobile");
        Ok(())
    }

    pub async fn verify_play_protect(&self, id: &str) -> Result<Value, String> {
        let adb = self
            .avo
            .adb_for(id)
            .ok_or_else(|| format!("device {id} is not running"))?;
        let gsf = adb
            .shell(
                "sqlite3 /data/data/com.google.android.gsf/databases/gservices.db \"select value from main where name='android_id';\" 2>/dev/null || settings get secure android_id",
                Duration::from_secs(8),
            )
            .await
            .unwrap_or_default();
        Ok(json!({
            "status": if gsf.trim().is_empty() { "unknown" } else { "checked" },
            "gsfId": gsf.trim(),
        }))
    }

    pub async fn fix_play_protect(&self, id: &str) -> Result<(), String> {
        let adb = self
            .avo
            .adb_for(id)
            .ok_or_else(|| format!("device {id} is not running"))?;
        let _ = adb
            .shell(
                "pm clear com.google.android.gms; pm clear com.android.vending; pm clear com.google.android.gsf",
                Duration::from_secs(15),
            )
            .await;
        Ok(())
    }

    // --- Macros & Sync ---

    fn macros_dir(&self) -> PathBuf {
        let d = self.dirs.root.join("mobile-macros");
        let _ = fs::create_dir_all(&d);
        d
    }

    pub fn list_mobile_macros(&self) -> Vec<MacroScript> {
        let mut out = Vec::new();
        if let Ok(ents) = fs::read_dir(self.macros_dir()) {
            for e in ents.flatten() {
                if e.path().extension().and_then(|s| s.to_str()) == Some("json")
                    && let Ok(raw) = fs::read(e.path())
                    && let Ok(m) = serde_json::from_slice::<MacroScript>(&raw)
                {
                    out.push(m);
                }
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn record_macro_input(&self, device_id: &str, ev: &ViewInputEvent) {
        let mut guard = self.recording_macro.lock().unwrap();
        if let Some(ref mut rec) = *guard
            && rec.device_id == device_id
        {
            let now = std::time::Instant::now();
            let delay_ms = now.duration_since(rec.last_event_at).as_millis() as u64;
            rec.last_event_at = now;
            rec.steps.push(MacroStep {
                kind: ev.kind.clone(),
                delay_ms,
                rx: ev.rx,
                ry: ev.ry,
                dy: ev.dy,
                code: ev.code,
                down: ev.down,
                text: ev.text.clone(),
            });
        }
    }

    pub fn start_macro_record(&self, device_id: &str, name: &str) {
        *self.recording_macro.lock().unwrap() = Some(crate::service::RecordingMacroState {
            id: Self::random_id(),
            name: if name.trim().is_empty() {
                "New Macro".into()
            } else {
                name.trim().to_string()
            },
            device_id: device_id.to_string(),
            last_event_at: std::time::Instant::now(),
            steps: Vec::new(),
        });
    }

    pub fn stop_macro_record(&self) -> Result<MacroScript, String> {
        let rec = self
            .recording_macro
            .lock()
            .unwrap()
            .take()
            .ok_or_else(|| "no macro recording in progress".to_string())?;
        let script = MacroScript {
            id: rec.id,
            name: rec.name,
            device_id: rec.device_id,
            created_at: chrono::Utc::now().to_rfc3339(),
            steps: rec.steps,
        };
        self.save_mobile_macro(&script)?;
        Ok(script)
    }

    pub fn recording_macro_device(&self) -> String {
        self.recording_macro
            .lock()
            .unwrap()
            .as_ref()
            .map(|r| r.device_id.clone())
            .unwrap_or_default()
    }

    pub async fn run_mobile_macro(&self, macro_id: &str, device_ids: &[String]) -> Result<(), String> {
        use std::sync::atomic::Ordering;
        let script = self
            .list_mobile_macros()
            .into_iter()
            .find(|m| m.id == macro_id)
            .ok_or_else(|| format!("macro {macro_id} not found"))?;
        self.macro_cancel.store(false, Ordering::SeqCst);
        for dev_id in device_ids {
            for step in &script.steps {
                if self.macro_cancel.load(Ordering::SeqCst) {
                    return Ok(());
                }
                if step.delay_ms > 0 {
                    tokio::time::sleep(Duration::from_millis(step.delay_ms.min(5000))).await;
                }
                if self.macro_cancel.load(Ordering::SeqCst) {
                    return Ok(());
                }
                self.avo.send_view_input(
                    dev_id,
                    &ViewInputEvent {
                        kind: step.kind.clone(),
                        phase: String::new(),
                        rx: step.rx,
                        ry: step.ry,
                        dy: step.dy,
                        code: step.code,
                        down: step.down,
                        text: step.text.clone(),
                    },
                );
            }
        }
        Ok(())
    }

    pub fn stop_mobile_macro(&self) {
        self.macro_cancel.store(true, std::sync::atomic::Ordering::SeqCst);
    }

    pub fn save_mobile_macro(&self, script: &MacroScript) -> Result<(), String> {
        let p = self.macros_dir().join(format!("{}.json", script.id));
        let raw = serde_json::to_vec_pretty(script).map_err(|e| e.to_string())?;
        fs::write(p, raw).map_err(|e| e.to_string())
    }

    pub fn delete_mobile_macro(&self, id: &str) -> Result<(), String> {
        let p = self.macros_dir().join(format!("{id}.json"));
        if p.exists() {
            fs::remove_file(p).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn start_mobile_sync(&self, master: &str, slaves: Vec<String>, jitter_ms: u64) -> Value {
        self.sync.start(master.to_string(), slaves.clone(), jitter_ms);
        self.avo.set_sync_role(master, "master", slaves.len());
        for s in &slaves {
            self.avo.set_sync_role(s, "slave", slaves.len());
        }
        self.mobile_sync_status()
    }

    pub fn stop_mobile_sync(&self) -> Value {
        if let Some((master, slaves)) = self.sync.stop_and_take() {
            self.avo.set_sync_role(&master, "", 0);
            for s in slaves {
                self.avo.set_sync_role(&s, "", 0);
            }
        }
        self.mobile_sync_status()
    }

    pub fn mobile_sync_status(&self) -> Value {
        let (active, master, slaves) = self.sync.status();
        json!({
            "active": active,
            "master": master,
            "slaves": slaves,
        })
    }

    pub fn mirror_master_input(self: &Arc<Self>, device_id: &str, ev: ViewInputEvent) {
        let Some((slaves, jitter_ms)) = self.sync.targets_for(device_id) else {
            return;
        };
        for slave in slaves {
            let avo = Arc::clone(&self.avo);
            let ev_clone = ev.clone();
            tokio::spawn(async move {
                if jitter_ms > 0 {
                    let mut b = [0u8; 2];
                    let _ = getrandom::getrandom(&mut b);
                    let delay = (u16::from_le_bytes(b) as u64) % jitter_ms.max(1);
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                avo.send_view_input(&slave, &ev_clone);
            });
        }
    }

    // --- Media Tool (yt-dlp) ---

    pub fn media_tool_status(&self) -> Value {
        let out = Command::new("yt-dlp").arg("--version").output();
        match out {
            Ok(o) if o.status.success() => json!({
                "installed": true,
                "version": String::from_utf8_lossy(&o.stdout).trim(),
            }),
            _ => json!({
                "installed": false,
                "version": "",
            }),
        }
    }

    pub async fn download_media(&self, req: &Value) -> Result<Value, String> {
        let url = req
            .get("url")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim()
            .to_string();
        if url.is_empty() {
            return Err("media URL is required".into());
        }
        let dir = req
            .get("dir")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs::download_dir().unwrap_or_else(|| self.dirs.uploads()));
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let out_tpl = dir.join("%(title)s.%(ext)s");
        let output = tokio::process::Command::new("yt-dlp")
            .args([
                "--no-playlist",
                "-o",
                &out_tpl.to_string_lossy(),
                "--print",
                "after_move:filepath",
                &url,
            ])
            .output()
            .await
            .map_err(|e| format!("run yt-dlp: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }
        let path = String::from_utf8_lossy(&output.stdout)
            .lines()
            .last()
            .unwrap_or_default()
            .trim()
            .to_string();
        Ok(json!({
            "path": path,
            "dir": dir.to_string_lossy(),
        }))
    }
}
