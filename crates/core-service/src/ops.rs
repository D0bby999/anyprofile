// SPDX-License-Identifier: AGPL-3.0-or-later

//! Extended CoreService operations: accounts, cookies, encrypted backups, storage cleanup,
//! APK host/store/launch, Mobile AFK/sync/macros/PlayProtect, Media, Pro, and Updater.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use argon2::{Algorithm, Argon2, Params, Version};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as B64;
use browser_engine::{cookies, netproxy, snapshot};
use futures_util::StreamExt;
use mobile_engine::apk;
use mobile_engine::drivers::SyncJitter;
use mobile_engine::types::{Device, ViewInputEvent};
use native_bridge::{disk, fs_cow};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use storage_core::error::StorageError;
use storage_core::secrets::{
    SERVICE_ACCOUNT_PASSWORD, SERVICE_COOKIE_KEY, SERVICE_PROXY, SERVICE_TOTP,
};
use storage_core::store::{MobileAPK, MobileDevice, Profile, ProfileFilter};
use zeroize::Zeroize;

use crate::CoreService;
use crate::dto::*;
use crate::pro::{self, PRO_ACCOUNT_CERT, PRO_ACCOUNT_DEVICE, PRO_ACCOUNT_LICENSE, PRO_VAULT};
use crate::service::{
    APK_ACCOUNT_CPUS, APK_ACCOUNT_RAM_MB, APK_HOST_NOTES, DEFAULT_MOBILE_DENSITY,
    DEFAULT_MOBILE_SCREEN_H, DEFAULT_MOBILE_SCREEN_W, normalize_legacy_apk_screen,
};

const BACKUP_MAGIC: &[u8] = b"APBACKUP1\n";
const BACKUP_TIME: u32 = 3;
const BACKUP_MEM_KIB: u32 = 64 * 1024;
const BACKUP_THREADS: u8 = 4;
const MIN_BACKUP_PASS_CHARS: usize = 8;
const MAX_COOKIE_FILE_BYTES: u64 = 5 * 1024 * 1024;
const PLAY_PROTECT_REG_URL: &str = "https://www.google.com/android/uncertified/";

#[derive(Debug, Serialize, Deserialize)]
struct BackupSecretEntry {
    service: String,
    account: String,
    value: Vec<u8>,
}

#[derive(Debug, Serialize, Deserialize)]
struct BackupManifest {
    format: i32,
    created: String,
}

fn derive_backup_key(password: &str, salt: &[u8], t: u32, m_kib: u32, p: u8) -> Result<Vec<u8>, String> {
    let params = Params::new(m_kib, t, p as u32, Some(32)).map_err(|e| e.to_string())?;
    let a2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = vec![0u8; 32];
    a2.hash_password_into(password.as_bytes(), salt, &mut key)
        .map_err(|e| format!("argon2 key derivation failed: {e}"))?;
    Ok(key)
}

fn is_safe_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn write_file_atomic_0600(dst: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = dst.with_extension(format!("tmp-{}", CoreService::random_id()));
    {
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
        }
        f.write_all(data).map_err(|e| e.to_string())?;
        f.sync_all().map_err(|e| e.to_string())?;
    }
    fs::rename(&tmp, dst).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

fn find_binary(name: &str, managed_dir: Option<&Path>) -> Option<(PathBuf, bool)> {
    if let Some(dir) = managed_dir {
        let candidate = dir.join(name);
        if candidate.is_file() {
            return Some((candidate, true));
        }
    }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        let p = Path::new(dir).join(name);
        if p.is_file() {
            return Some((p, false));
        }
    }
    if let Ok(path_var) = std::env::var("PATH") {
        for entry in std::env::split_paths(&path_var) {
            let p = entry.join(name);
            if p.is_file() {
                return Some((p, false));
            }
        }
    }
    None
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
        if let Err(e) = self
            .secrets
            .delete(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key)
            && !matches!(e, StorageError::SecretNotFound)
        {
            return Err(format!("delete account password: {e}"));
        }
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
        if let Err(e) = self.secrets.delete(SERVICE_TOTP, &acc.secret_key)
            && !matches!(e, StorageError::SecretNotFound)
        {
            return Err(format!("delete TOTP secret: {e}"));
        }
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
        let mut list = resp
            .get("cookies")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for c in &mut list {
            if let Some(obj) = c.as_object_mut()
                && let Some(exp) = obj.get("expires").and_then(Value::as_f64)
                && exp < 0.0
            {
                obj.insert("expires".into(), json!(0));
            }
        }
        let body = serde_json::to_vec_pretty(&list).map_err(|e| e.to_string())?;
        write_file_atomic_0600(dst, &body)?;
        Ok(list.len())
    }

    pub async fn import_cookies_file(&self, profile_id: &str, src: &Path) -> Result<CookieImport, String> {
        let meta = fs::metadata(src).map_err(|e| e.to_string())?;
        if meta.len() > MAX_COOKIE_FILE_BYTES {
            return Err("cookie file exceeds 5 MB limit".into());
        }
        let raw = fs::read(src).map_err(|e| e.to_string())?;
        let (cs, skipped) = cookies::parse(&raw)?;
        let domains = cookies::top_domains(&cs, 5);
        let site_mismatch = self.detect_cookie_site_mismatch(profile_id, &domains);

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
                m.insert(
                    "path".into(),
                    json!(if c.path.is_empty() { "/" } else { &c.path }),
                );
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

        // Batch 200 cookies per CDP call to stay well under WebSocket frame limits.
        for chunk in cdp_cookies.chunks(200) {
            let params = json!({"cookies": chunk});
            if conn
                .call("", "Storage.setCookies", Some(params.clone()), Duration::from_secs(15))
                .await
                .is_err()
            {
                conn.call("", "Network.setCookies", Some(params), Duration::from_secs(15))
                    .await
                    .map_err(|e| format!("CDP cookies import: {e}"))?;
            }
        }
        self.notify("profiles");
        Ok(CookieImport {
            imported: cs.len(),
            skipped,
            domains,
            site_mismatch,
        })
    }

    fn detect_cookie_site_mismatch(&self, profile_id: &str, domains: &[String]) -> String {
        let Ok(prof) = self.store.get_profile(profile_id) else {
            return String::new();
        };
        if prof.sites.is_empty() || domains.is_empty() {
            return String::new();
        }
        let Ok(all_sites) = self.sites() else {
            return String::new();
        };
        let expected: Vec<String> = all_sites
            .into_iter()
            .filter(|s| prof.sites.contains(&s.id))
            .flat_map(|s| s.domains)
            .collect();
        if expected.is_empty() {
            return String::new();
        }
        let any_match = domains.iter().any(|d| {
            let dl = d.trim_start_matches('.').to_ascii_lowercase();
            expected.iter().any(|e| {
                let el = e.trim_start_matches('.').to_ascii_lowercase();
                dl == el || dl.ends_with(&format!(".{el}"))
            })
        });
        if any_match {
            String::new()
        } else {
            domains.first().cloned().unwrap_or_default()
        }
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
        Self::apply_proxy_network(&mut prof, &px);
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
        let count = inp.count.max(1);
        if count > 100 {
            return Err("count must be between 1 and 100".into());
        }
        let proxy_mode = if inp.proxy.trim().is_empty() {
            "auto"
        } else {
            inp.proxy.trim()
        };
        let free_proxies = if proxy_mode == "auto" {
            let ids = self.free_proxy_ids();
            if ids.len() < count {
                return Err(format!(
                    "need {count} free proxies, only {} available",
                    ids.len()
                ));
            }
            ids
        } else {
            Vec::new()
        };

        let engine = if inp.engine.trim().is_empty() {
            src.engine.clone()
        } else {
            inp.engine.trim().to_string()
        };
        let base = if inp.base_name.trim().is_empty() {
            src.name.clone()
        } else {
            inp.base_name.trim().to_string()
        };

        let mut free_iter = free_proxies.into_iter();
        let mut out = Vec::with_capacity(count);
        for i in 0..count {
            let name = if count == 1 && !inp.base_name.trim().is_empty() {
                base.clone()
            } else {
                format!("{base} {}", i + 1)
            };
            let proxy_id = match proxy_mode {
                "auto" => free_iter.next().unwrap_or_default(),
                "none" => String::new(),
                other => other.to_string(),
            };
            // Always mint a fresh persona_id & random seed (never duplicate fingerprint across accounts).
            let created = self.create_profile(&NewProfile {
                name,
                engine: engine.clone(),
                proxy_id,
                timezone: String::new(),
                languages: String::new(),
                ui_locale: String::new(),
                sites: src.sites.clone(),
                start_url: src.start_url.clone(),
                notes: src.notes.clone(),
                tags: src.tags.clone(),
                folder_id: src.folder_id.clone(),
                persona_id: String::new(),
            })?;
            for ext_id in &src.extensions {
                let _ = self.store.set_profile_extension(&created.id, ext_id, true);
            }
            out.push(created);
        }
        self.notify("profiles");
        Ok(out)
    }

    // --- Storage Cleanup, Snapshots, Encrypted Backups, Updates ---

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
        for trashed in [false, true] {
            let profiles = self
                .store
                .list_profiles(&ProfileFilter {
                    trashed,
                    ..Default::default()
                })
                .unwrap_or_default();
            for p in profiles {
                for s in self.store.snapshots(&p.id).unwrap_or_default() {
                    let _ = fs::remove_file(self.dirs.profile_snapshots(&p.id).join(&s.file));
                    let _ = self.store.delete_snapshot(s.id);
                }
            }
        }
        let snaps_root = self.dirs.snapshots();
        if snaps_root.exists() {
            let _ = fs::remove_dir_all(&snaps_root);
            let _ = fs::create_dir_all(&snaps_root);
        }
        self.notify("snapshots");
        Ok(())
    }

    pub fn clear_cache(&self) -> Result<i64, String> {
        let running: HashSet<String> = self
            .launcher
            .running_infos()
            .into_iter()
            .map(|i| i.profile_id)
            .collect();
        let cache_subs = [
            "Default/Cache",
            "Default/Code Cache",
            "Default/GPUCache",
            "Default/Service Worker/CacheStorage",
            "Default/Service Worker/ScriptCache",
            "Default/DawnGraphiteCache",
            "Default/DawnWebGPUCache",
            "Default/Blob Storage",
            "ShaderCache",
            "GrShaderCache",
            "GraphiteDawnCache",
            "Crashpad",
        ];
        let mut freed = 0i64;
        if let Ok(entries) = fs::read_dir(self.dirs.profiles()) {
            for e in entries.flatten() {
                if let Some(id) = e.file_name().to_str()
                    && running.contains(id)
                {
                    continue;
                }
                let p = e.path();
                for sub in cache_subs {
                    let target = p.join(sub);
                    if target.exists() {
                        freed += disk::unique_dir_size(&[target.as_path()]);
                        let _ = fs::remove_dir_all(&target);
                    }
                }
            }
        }
        // Prune logs older than 7 days.
        if let Ok(entries) = fs::read_dir(self.dirs.logs()) {
            let cutoff = std::time::SystemTime::now()
                .checked_sub(Duration::from_secs(7 * 86400))
                .unwrap_or(std::time::UNIX_EPOCH);
            for e in entries.flatten() {
                if let Ok(meta) = e.metadata()
                    && meta.is_file()
                    && meta.modified().is_ok_and(|m| m < cutoff)
                {
                    freed += meta.len() as i64;
                    let _ = fs::remove_file(e.path());
                }
            }
        }
        self.notify("settings");
        Ok(freed)
    }

    pub fn clear_uploads(&self) -> Result<i64, String> {
        let dir = self.dirs.uploads();
        let freed = disk::unique_dir_size(&[dir.as_path()]);
        if dir.exists() {
            let _ = fs::remove_dir_all(&dir);
        }
        let _ = fs::create_dir_all(&dir);
        self.notify("settings");
        Ok(freed)
    }

    pub fn delete_orphans(&self, names: &[String]) -> Result<(), String> {
        let verified_orphans: HashSet<String> = self.orphan_ids().into_iter().collect();
        let running: HashSet<String> = self
            .launcher
            .running_infos()
            .into_iter()
            .map(|i| i.profile_id)
            .collect();
        let root = self.dirs.profiles();
        for name in names {
            if !verified_orphans.contains(name) || running.contains(name) {
                continue;
            }
            let target = root.join(name);
            if target.exists() {
                fs::remove_dir_all(&target).map_err(|e| e.to_string())?;
            }
            let _ = self.secrets.delete(SERVICE_COOKIE_KEY, name);
            let snap_dir = self.dirs.profile_snapshots(name);
            if snap_dir.exists() {
                let _ = fs::remove_dir_all(&snap_dir);
            }
        }
        self.notify("settings");
        Ok(())
    }

    pub fn export_backup(&self, dst: &Path, password: &str) -> Result<BackupResult, String> {
        if password.chars().count() < MIN_BACKUP_PASS_CHARS {
            return Err(format!(
                "backup_password_short: the password needs at least {MIN_BACKUP_PASS_CHARS} characters"
            ));
        }
        let running = self.launcher.running_infos();
        if !running.is_empty() {
            return Err(format!(
                "backup_profiles_open: close the {} open profiles first",
                running.len()
            ));
        }
        self.store.checkpoint_wal().map_err(|e| e.to_string())?;

        let mut profiles = Vec::new();
        for trashed in [false, true] {
            let mut batch = self
                .store
                .list_profiles(&ProfileFilter {
                    trashed,
                    ..Default::default()
                })
                .map_err(|e| e.to_string())?;
            profiles.append(&mut batch);
        }
        let proxies = self.store.list_proxies().map_err(|e| e.to_string())?;
        let exts = self.store.list_extensions().map_err(|e| e.to_string())?;

        let mut sec_entries: Vec<BackupSecretEntry> = Vec::new();
        let mut add_secret = |service: &str, account: &str| -> Result<(), String> {
            match self.secrets.get(service, account) {
                Ok(v) => {
                    sec_entries.push(BackupSecretEntry {
                        service: service.to_string(),
                        account: account.to_string(),
                        value: v,
                    });
                    Ok(())
                }
                Err(StorageError::SecretNotFound) => Ok(()),
                Err(e) => Err(format!("read {service}: {e}")),
            }
        };

        for px in &proxies {
            add_secret(SERVICE_PROXY, &px.id)?;
        }
        let mut account_count = 0usize;
        for prof in &profiles {
            add_secret(SERVICE_COOKIE_KEY, &prof.id)?;
            for acc in &prof.accounts {
                account_count += 1;
                if acc.has_password {
                    add_secret(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key)?;
                }
                if acc.has_totp {
                    add_secret(SERVICE_TOTP, &acc.secret_key)?;
                }
            }
        }
        for acct in [PRO_ACCOUNT_LICENSE, PRO_ACCOUNT_CERT, PRO_ACCOUNT_DEVICE] {
            add_secret(PRO_VAULT, acct)?;
        }

        let mut sec_json = serde_json::to_vec(&sec_entries).map_err(|e| e.to_string())?;
        for s in &mut sec_entries {
            s.value.zeroize();
        }
        let db_bytes = fs::read(self.dirs.db()).map_err(|e| e.to_string())?;

        let mut salt = [0u8; 16];
        getrandom::getrandom(&mut salt).map_err(|e| e.to_string())?;
        let mut key = derive_backup_key(password, &salt, BACKUP_TIME, BACKUP_MEM_KIB, BACKUP_THREADS)?;

        let tmp = dst.with_extension(format!("tmp-{}", Self::random_id()));
        let write_res = (|| -> Result<u64, String> {
            let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let _ = f.set_permissions(fs::Permissions::from_mode(0o600));
            }
            let mut head = Vec::with_capacity(BACKUP_MAGIC.len() + 16 + 9);
            head.extend_from_slice(BACKUP_MAGIC);
            head.extend_from_slice(&salt);
            head.extend_from_slice(&BACKUP_TIME.to_be_bytes());
            head.extend_from_slice(&BACKUP_MEM_KIB.to_be_bytes());
            head.push(BACKUP_THREADS);
            f.write_all(&head).map_err(|e| e.to_string())?;

            let mut ar = snapshot::Archive::new(f, &key)?;
            let manifest = serde_json::to_vec(&BackupManifest {
                format: 1,
                created: chrono::Utc::now().to_rfc3339(),
            })
            .map_err(|e| e.to_string())?;
            ar.add_file("manifest.json", &manifest)?;
            ar.add_file("anyprofile.db", &db_bytes)?;
            ar.add_file("secrets.json", &sec_json)?;

            for p in &profiles {
                let dir = self.dirs.profile(&p.id);
                if dir.exists() {
                    ar.add_dir(&dir, &format!("profiles/{}", p.id), &|rel, _| {
                        rel.contains("/Cache/") || rel.contains("/Code Cache/") || rel.contains("/GPUCache/")
                    })?;
                }
            }
            if self.dirs.extensions().exists() {
                ar.add_dir(&self.dirs.extensions(), "extensions", &|_, _| false)?;
            }
            if self.dirs.recipes().exists() {
                ar.add_dir(&self.dirs.recipes(), "recipes", &|_, _| false)?;
            }
            let body_bytes = ar.finish()?;
            Ok(body_bytes + head.len() as u64)
        })();

        sec_json.zeroize();
        key.zeroize();

        let bytes = match write_res {
            Ok(n) => {
                fs::rename(&tmp, dst).map_err(|e| {
                    let _ = fs::remove_file(&tmp);
                    e.to_string()
                })?;
                n
            }
            Err(e) => {
                let _ = fs::remove_file(&tmp);
                return Err(e);
            }
        };

        Ok(BackupResult {
            profiles: profiles.len(),
            proxies: proxies.len(),
            accounts: account_count,
            extensions: exts.len(),
            bytes,
            profiles_here: 0,
            proxies_here: 0,
        })
    }

    pub fn import_backup(&self, src: &Path, password: &str) -> Result<BackupResult, String> {
        let f = fs::File::open(src).map_err(|e| e.to_string())?;
        let mut r = BufReader::new(f);
        let mut head = [0u8; 35];
        if r.read_exact(&mut head).is_err() || &head[..BACKUP_MAGIC.len()] != BACKUP_MAGIC {
            return Err("backup_not_a_backup: this is not an AnyProfile backup".into());
        }
        let salt = &head[10..26];
        let t = u32::from_be_bytes(head[26..30].try_into().unwrap());
        let m = u32::from_be_bytes(head[30..34].try_into().unwrap());
        let p = head[34];
        if t == 0 || t > 10 || !(8 * 1024..=1024 * 1024).contains(&m) || p == 0 || p > 16 {
            return Err("backup_not_a_backup: invalid backup header parameters".into());
        }

        let mut key = derive_backup_key(password, salt, t, m, p)?;
        let staging = self.dirs.root.join(format!(".import-{}", Self::random_id()));
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

        let read_res = snapshot::read_keeping(r, &key, &staging, &|name| name == "secrets.json");
        key.zeroize();
        let mut kept = match read_res {
            Ok(k) => k,
            Err(_) => {
                let _ = fs::remove_dir_all(&staging);
                return Err("backup_wrong_password: wrong password, or the file is damaged".into());
            }
        };

        let mut sec_raw = kept.remove("secrets.json").unwrap_or_default();
        let mut sec_entries: Vec<BackupSecretEntry> =
            serde_json::from_slice(&sec_raw).map_err(|_| {
                sec_raw.zeroize();
                let _ = fs::remove_dir_all(&staging);
                "backup_not_a_backup: missing or invalid secrets.json".to_string()
            })?;
        sec_raw.zeroize();

        let db_path = staging.join("anyprofile.db");
        if !db_path.exists() {
            for s in &mut sec_entries {
                s.value.zeroize();
            }
            let _ = fs::remove_dir_all(&staging);
            return Err("backup_not_a_backup: archive does not contain anyprofile.db".into());
        }

        let existing_profiles = self.store.profile_count().unwrap_or(0) as usize;
        let existing_proxies = self.store.list_proxies().map(|v| v.len()).unwrap_or(0);

        let report = match self
            .store
            .merge(&db_path, Some(|_: &storage_core::store::MergeResult| Ok(())))
        {
            Ok(rep) => rep,
            Err(e) => {
                for s in &mut sec_entries {
                    s.value.zeroize();
                }
                let _ = fs::remove_dir_all(&staging);
                return Err(e.to_string());
            }
        };

        // Move restored profile/extension/recipe directories only for IDs that do not already exist locally.
        let staged_profiles = staging.join("profiles");
        if staged_profiles.is_dir()
            && let Ok(ents) = fs::read_dir(&staged_profiles)
        {
            for ent in ents.flatten() {
                if let Some(id) = ent.file_name().to_str()
                    && is_safe_id(id)
                {
                    let dst_dir = self.dirs.profile(id);
                    if !dst_dir.exists() {
                        let _ = fs::rename(ent.path(), &dst_dir)
                            .or_else(|_| fs_cow::clone_dir(&ent.path(), &dst_dir));
                    }
                }
            }
        }
        let staged_exts = staging.join("extensions");
        let mut ext_count = 0usize;
        if staged_exts.is_dir()
            && let Ok(ents) = fs::read_dir(&staged_exts)
        {
            for ent in ents.flatten() {
                if let Some(id) = ent.file_name().to_str()
                    && is_safe_id(id)
                {
                    let dst_dir = self.dirs.extension(id);
                    if !dst_dir.exists() {
                        let _ = fs::rename(ent.path(), &dst_dir)
                            .or_else(|_| fs_cow::clone_dir(&ent.path(), &dst_dir));
                        ext_count += 1;
                    }
                }
            }
        }
        let staged_recipes = staging.join("recipes");
        if staged_recipes.is_dir()
            && let Ok(ents) = fs::read_dir(&staged_recipes)
        {
            let _ = fs::create_dir_all(self.dirs.recipes());
            for ent in ents.flatten() {
                let dst = self.dirs.recipes().join(ent.file_name());
                if !dst.exists() {
                    let _ = fs::rename(ent.path(), &dst).or_else(|_| fs::copy(ent.path(), &dst).map(|_| ()));
                }
            }
        }

        // Merge secrets without clobbering existing local secrets; always clean staging & zeroize.
        let mut restored_accounts: HashSet<String> = HashSet::new();
        let mut restore_err: Option<String> = None;
        for entry in &mut sec_entries {
            if restore_err.is_none()
                && matches!(
                    self.secrets.get(&entry.service, &entry.account),
                    Err(StorageError::SecretNotFound)
                )
            {
                match self.secrets.set(&entry.service, &entry.account, &entry.value) {
                    Ok(()) => {
                        if entry.service == SERVICE_ACCOUNT_PASSWORD || entry.service == SERVICE_TOTP
                        {
                            restored_accounts.insert(entry.account.clone());
                        }
                    }
                    Err(e) => {
                        restore_err = Some(format!("restore secret {}: {e}", entry.service));
                    }
                }
            }
            entry.value.zeroize();
        }
        let _ = fs::remove_dir_all(&staging);
        if let Some(err) = restore_err {
            return Err(err);
        }

        self.notify("profiles");
        self.notify("proxies");
        self.notify("extensions");
        Ok(BackupResult {
            profiles: report.profiles.len(),
            proxies: report.proxies.len(),
            accounts: restored_accounts.len(),
            extensions: ext_count,
            bytes: fs::metadata(src).map(|m| m.len()).unwrap_or(0),
            profiles_here: existing_profiles,
            proxies_here: existing_proxies,
        })
    }

    pub async fn check_update_live(&self) -> UpdateStatus {
        let auto = self.store.get_setting("update_auto").unwrap_or_default() != "0";
        let now = chrono::Utc::now().to_rfc3339();
        if let Ok(m) = crate::updater::fetch_manifest(&self.version).await {
            let plat = crate::updater::platform();
            let has_asset = m
                .assets
                .get(plat)
                .is_some_and(|a| {
                    crate::updater::verify_asset_sig(&m.version, plat, &a.sha256, &a.sig).is_ok()
                });
            let available = Self::semver_newer(&m.version, &self.version);
            let ready = available && has_asset && !crate::updater::store_managed();
            let _ = self.store.set_setting("update_latest", &m.version);
            let _ = self.store.set_setting("update_date", &m.date);
            let _ = self.store.set_setting("update_notes", &m.notes);
            let _ = self.store.set_setting("update_checked_at", &now);
            let _ = self
                .store
                .set_setting("update_ready", if ready { "1" } else { "0" });
            self.notify("update");
            return UpdateStatus {
                current: self.version.clone(),
                latest: m.version,
                date: m.date,
                notes: m.notes,
                available,
                checked_at: now,
                auto,
                ready,
            };
        }

        // Fallback to GitHub releases API when latest.json is unreachable.
        let Ok(client) = reqwest::Client::builder()
            .user_agent(format!("AnyProfile/{}", self.version))
            .timeout(Duration::from_secs(10))
            .build()
        else {
            return self.update_status();
        };
        let url = "https://api.github.com/repos/D0bby999/anyprofile/releases/latest";
        if let Ok(resp) = client.get(url).send().await
            && resp.status().is_success()
            && let Ok(v) = resp.json::<Value>().await
        {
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
            let date = v
                .get("published_at")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            let available = Self::semver_newer(&tag, &self.version);
            let _ = self.store.set_setting("update_latest", &tag);
            let _ = self.store.set_setting("update_date", &date);
            let _ = self.store.set_setting("update_notes", &notes);
            let _ = self.store.set_setting("update_checked_at", &now);
            let _ = self.store.set_setting("update_ready", "0");
            self.notify("update");
            return UpdateStatus {
                current: self.version.clone(),
                latest: tag,
                date,
                notes,
                available,
                checked_at: now,
                auto,
                ready: false,
            };
        }
        self.update_status()
    }

    pub async fn install_update<F>(&self, on_progress: F) -> Result<(), String>
    where
        F: FnMut(u64, u64),
    {
        if crate::updater::store_managed() {
            return Err(
                "updates for the Microsoft Store edition are delivered through Microsoft Store"
                    .into(),
            );
        }
        let running_web = self.launcher.running_infos().len();
        let running_mob = self.avo.running_devices().len();
        if running_web + running_mob > 0 {
            return Err(format!(
                "profiles_open: close the {running_web} running browser(s) and {running_mob} mobile device(s) before updating"
            ));
        }
        let manifest = crate::updater::fetch_manifest(&self.version).await?;
        if !Self::semver_newer(&manifest.version, &self.version) {
            return Err("AnyProfile is already up to date".into());
        }
        let dl_dir = self.dirs.root.join("updates");
        let pkg = crate::updater::download_verified_asset(
            &self.version,
            &manifest,
            &dl_dir,
            on_progress,
        )
        .await?;
        crate::updater::apply_update(&pkg, std::process::id())
    }

    pub fn remove_engine_version(&self, engine_id: &str, version: &str) -> Result<(), String> {
        if !is_safe_id(engine_id) {
            return Err("invalid engine id".into());
        }
        if version.is_empty() || version.contains(['/', '\\']) || version == "." || version == ".." {
            return Err("invalid engine version".into());
        }
        let eng = self
            .engines
            .iter()
            .find(|e| e.id() == engine_id)
            .ok_or_else(|| format!("unknown engine: {engine_id}"))?;

        let running: HashSet<String> = self
            .launcher
            .running_infos()
            .into_iter()
            .map(|i| i.profile_id)
            .collect();
        let all_profiles = self
            .store
            .list_profiles(&ProfileFilter::default())
            .map_err(|e| e.to_string())?;
        let using: Vec<Profile> = all_profiles
            .into_iter()
            .filter(|p| p.engine == engine_id && p.engine_version == version)
            .collect();
        if using.iter().any(|p| running.contains(&p.id)) {
            return Err("close running profiles using this engine version first".into());
        }

        let fallback_ver = eng
            .releases()
            .into_iter()
            .find(|r| r.version != version && eng.status(&r.version).installed)
            .map(|r| r.version);
        if !using.is_empty() && fallback_ver.is_none() {
            return Err("cannot remove the only installed engine version while profiles depend on it".into());
        }
        if let Some(ref next_ver) = fallback_ver {
            for mut p in using {
                p.engine_version = next_ver.clone();
                let _ = self.store.update_profile(&p);
                let _ = self.store.reset_fingerprint(&p.id);
            }
        }

        let dir = self.dirs.engines().join(engine_id).join(version);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        self.notify("engines");
        self.notify("profiles");
        Ok(())
    }

    // --- Pro Licensing & Account ---

    pub fn pro_status(&self) -> ProStatus {
        let mut st = pro::read_status(&self.secrets);
        // Legacy pre-JWT Pro compatibility: if no certificate exists yet, honor persisted pro_state for a stored key.
        let has_cert = self
            .secrets
            .get(PRO_VAULT, PRO_ACCOUNT_CERT)
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
            .is_some_and(|s| !s.trim().is_empty());
        if !has_cert
            && !st.key.is_empty()
            && let Ok(raw) = self.store.get_setting("pro_state")
            && let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw)
            && let Some(state) = v.get("state").and_then(|x| x.as_str())
            && (state == "active" || state == "past_due")
        {
            st.active = true;
            st.state = state.to_string();
        }
        st
    }

    pub fn require_pro(&self) -> Result<(), String> {
        if self.pro_status().active {
            return Ok(());
        }
        Err("pro_required: AnyProfile Pro is required for Mobile and APK features".into())
    }

    pub async fn pro_check(&self) -> ProStatus {
        let st = pro::refresh_certificate(&self.secrets, &self.install_id(), &self.version).await;
        self.notify("pro");
        st
    }

    pub async fn pro_account_login<F>(&self, open_browser: F) -> Result<ProAccountStatus, String>
    where
        F: FnOnce(&str) -> Result<(), String>,
    {
        let st =
            pro::account_login_oauth(&self.secrets, &self.install_id(), &self.version, open_browser)
                .await?;
        self.notify("pro");
        Ok(st)
    }

    pub async fn pro_portal_url(&self) -> Result<String, String> {
        pro::portal_url(&self.secrets, &self.install_id()).await
    }

    pub async fn submit_feedback(&self, input: FeedbackInput) -> Result<FeedbackReceipt, String> {
        let diag = if input.include_diagnostics {
            Some(self.diagnostics())
        } else {
            None
        };
        pro::submit_feedback(
            &self.secrets,
            &self.install_id(),
            &self.version,
            &input,
            diag.as_deref(),
        )
        .await
    }

    pub fn install_id(&self) -> String {
        if let Ok(id) = self.store.get_setting("pro_install_id")
            && !id.is_empty()
        {
            return id;
        }
        if let Ok(id) = self.store.get_setting("install_id")
            && !id.is_empty()
        {
            let _ = self.store.set_setting("pro_install_id", &id);
            return id;
        }
        let id = uuid::Uuid::new_v4().to_string();
        let _ = self.store.set_setting("pro_install_id", &id);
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

    pub async fn pro_deactivate(&self) -> Result<(), String> {
        pro::deactivate(&self.secrets, &self.install_id()).await?;
        self.notify("pro");
        Ok(())
    }

    pub async fn pro_devices(&self) -> Result<Vec<DeviceInfo>, String> {
        pro::license_devices(&self.secrets).await
    }

    pub async fn pro_remove_device(&self, target_install_id: &str) -> Result<(), String> {
        pro::remove_license_device(&self.secrets, target_install_id).await
    }

    pub async fn pro_account_status(&self) -> ProAccountStatus {
        pro::account_status(&self.secrets, &self.install_id()).await
    }

    pub async fn pro_account_link(&self, key: &str) -> Result<ProAccountStatus, String> {
        let st =
            pro::account_link(&self.secrets, &self.install_id(), key, &self.version).await?;
        self.notify("pro");
        Ok(st)
    }

    pub async fn pro_account_devices(&self) -> Result<Vec<AccountDevice>, String> {
        pro::account_devices(&self.secrets, &self.install_id()).await
    }

    pub async fn pro_account_remove_device(&self, install_id: &str) -> Result<(), String> {
        pro::account_remove_device(&self.secrets, &self.install_id(), install_id).await
    }

    pub async fn pro_account_activate(&self) -> Result<ProStatus, String> {
        let st = pro::account_activate(&self.secrets, &self.install_id(), &self.version).await?;
        self.notify("pro");
        Ok(st)
    }

    pub fn pro_account_sign_out(&self) {
        pro::sign_out_account(&self.secrets);
        self.notify("pro");
    }

    // --- APK Host (strictly isolated from multi-account clones), Launch, Store, Accounts ---

    pub fn apk_host_config(&self) -> ApkHostConfig {
        let profile = self
            .store
            .get_setting("apk_host_profile")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "game".into());
        let (def_ram, def_cpu, def_gms) = match profile.as_str() {
            "light" => (2048, 2, false),
            "game" => (4096, 4, true),
            _ => (APK_ACCOUNT_RAM_MB, APK_ACCOUNT_CPUS, true),
        };
        let ram_mb = self
            .store
            .get_setting("apk_host_ram_mb")
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(def_ram);
        let cpus = self
            .store
            .get_setting("apk_host_cpus")
            .ok()
            .and_then(|s| s.parse::<i32>().ok())
            .filter(|&v| v > 0)
            .unwrap_or(def_cpu);
        let with_gms = match self.store.get_setting("apk_host_with_gms").ok().as_deref() {
            Some("0") => false,
            Some("1") => true,
            _ => def_gms,
        };
        let keep_running = self
            .store
            .get_setting("apk_host_keep_running")
            .unwrap_or_default()
            == "1";
        ApkHostConfig {
            profile,
            ram_mb,
            cpus,
            with_gms,
            keep_running,
        }
    }

    pub fn update_apk_host_config(&self, cfg: &ApkHostConfig) -> Result<ApkHostConfig, String> {
        let profile = match cfg.profile.as_str() {
            "light" | "game" | "custom" => cfg.profile.as_str(),
            _ => "custom",
        };
        let (ram_mb, cpus, with_gms) = match profile {
            "light" => (2048, 2, false),
            "game" => (4096, 4, true),
            _ => (
                cfg.ram_mb.clamp(1024, 16384),
                cfg.cpus.clamp(1, 16),
                cfg.with_gms,
            ),
        };
        self.store
            .set_setting("apk_host_profile", profile)
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting("apk_host_ram_mb", &ram_mb.to_string())
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting("apk_host_cpus", &cpus.to_string())
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting("apk_host_with_gms", if with_gms { "1" } else { "0" })
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting(
                "apk_host_keep_running",
                if cfg.keep_running { "1" } else { "0" },
            )
            .map_err(|e| e.to_string())?;

        if let Some(host_id) = self.apk_host_device_id()
            && let Ok(mut host) = self.store.get_mobile_device(&host_id)
        {
            host.ram_mb = ram_mb;
            host.cpus = cpus;
            host.with_gms = with_gms;
            let _ = self.store.update_mobile_device(&host);
            self.avo.set_keep_running(&host_id, cfg.keep_running);
        }
        self.notify("apk");
        Ok(self.apk_host_config())
    }

    pub fn apk_host_device_id(&self) -> Option<String> {
        let devices = self
            .store
            .list_mobile_devices(&ProfileFilter::default())
            .unwrap_or_default();
        // Identify the single shared APK Host strictly by marker notes (never fall back to user clones).
        devices
            .iter()
            .find(|d| d.notes == APK_HOST_NOTES)
            .or_else(|| {
                devices
                    .iter()
                    .find(|d| d.apk_package.is_empty() && (d.name == "APK Runner" || d.name == "APK Host"))
            })
            .map(|d| d.id.clone())
    }

    pub fn apk_host_status(&self) -> ApkHostInfo {
        let cfg = self.apk_host_config();
        let host_id = self.apk_host_device_id();
        let running = self.avo.running_devices();
        let state = host_id
            .as_deref()
            .and_then(|id| running.iter().find(|r| r.device_id == id))
            .map(|r| r.state.clone())
            .unwrap_or_else(|| "stopped".into());
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(id) = host_id.as_deref() {
            dirs.push(self.dirs.mobile_device(id));
        }
        if let Ok(devs) = self.store.list_mobile_devices(&ProfileFilter::default()) {
            for d in devs {
                if d.notes != APK_HOST_NOTES && !d.apk_package.is_empty() {
                    dirs.push(self.dirs.mobile_device(&d.id));
                }
            }
        }
        let dir_refs: Vec<&Path> = dirs.iter().map(PathBuf::as_path).collect();
        let disk_mb = if dir_refs.is_empty() {
            0
        } else {
            disk::unique_dir_size(&dir_refs) >> 20
        };
        let active_package = if state == "stopped" {
            if let Ok(mut g) = self.apk_host_active_pkg.lock() {
                g.clear();
            }
            String::new()
        } else {
            self.apk_host_active_pkg
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default()
        };
        ApkHostInfo {
            host_id: host_id.unwrap_or_default(),
            state,
            disk_mb,
            profile: cfg.profile,
            ram_mb: cfg.ram_mb,
            cpus: cfg.cpus,
            with_gms: cfg.with_gms,
            keep_running: cfg.keep_running,
            active_package,
        }
    }

    fn ensure_apk_host(&self) -> Result<String, String> {
        if let Some(existing) = self.apk_host_device_id() {
            if let Ok(mut host) = self.store.get_mobile_device(&existing)
                && normalize_legacy_apk_screen(&mut host)
            {
                let _ = self.store.update_mobile_device(&host);
            }
            return Ok(existing);
        }
        let cfg = self.apk_host_config();
        let mut host = MobileDevice {
            id: Self::random_id(),
            name: "APK Runner".into(),
            driver: "avo".into(),
            platform: "android".into(),
            ram_mb: cfg.ram_mb,
            cpus: cfg.cpus,
            preset: "afk".into(),
            screen_w: DEFAULT_MOBILE_SCREEN_W,
            screen_h: DEFAULT_MOBILE_SCREEN_H,
            density: DEFAULT_MOBILE_DENSITY,
            with_gms: cfg.with_gms,
            notes: APK_HOST_NOTES.into(),
            apk_package: String::new(),
            ..Default::default()
        };
        self.store
            .create_mobile_device(&mut host)
            .map_err(|e| e.to_string())?;
        Ok(host.id)
    }

    fn view_badge_for_proxy(&self, proxy_id: &str) -> mobile_engine::types::ViewBadge {
        if !proxy_id.is_empty()
            && let Ok(px) = self.store.get_proxy(proxy_id)
        {
            mobile_engine::types::ViewBadge {
                country: px.country,
                label: px.label,
                status: if px.failed_at.is_empty() {
                    "ok".into()
                } else {
                    "error".into()
                },
            }
        } else {
            mobile_engine::types::ViewBadge::default()
        }
    }

    pub async fn launch_apk(&self, pkg: &str, device_id: &str) -> Result<(), String> {
        self.require_pro()?;
        Self::validate_package_name(pkg)?;
        let mut apk_rec = self
            .store
            .get_mobile_apk(pkg)
            .map_err(|e| e.to_string())?;
        let existing_host_id = self.apk_host_device_id();
        let (target_id, using_host) = if !device_id.is_empty() {
            let is_host = existing_host_id.as_deref() == Some(device_id);
            (device_id.to_string(), is_host)
        } else if !apk_rec.device_id.is_empty() {
            // Imported APKs store the APK Host ID in device_id; treat that as using the shared host.
            let is_host = existing_host_id.as_deref() == Some(apk_rec.device_id.as_str());
            (apk_rec.device_id.clone(), is_host)
        } else {
            let _create_host = self.lock_mobile_launch("").await;
            (self.ensure_apk_host()?, true)
        };
        let _launch = self.lock_mobile_launch(&target_id).await;
        let was_running = self.avo.is_running_or_starting(&target_id);

        // Guard against silent cross-app proxy leaks on the shared APK Host: refuse to switch
        // upstream while another app with a different proxy is active on the running host.
        if using_host && was_running {
            let active_pkg = self
                .apk_host_active_pkg
                .lock()
                .map(|g| g.clone())
                .unwrap_or_default();
            if let Ok(host_dev) = self.store.get_mobile_device(&target_id)
                && host_dev.proxy_id != apk_rec.proxy_id
                && !active_pkg.is_empty()
                && active_pkg != pkg
            {
                return Err(format!(
                    "APK Host is already running {active_pkg} with a different proxy. Close it first or create a separate multi-account to avoid mixing IPs."
                ));
            }
        }

        // Sync proxy and (before cold boot) device identity onto the shared APK Host.
        if using_host {
            if let Ok(mut host_dev) = self.store.get_mobile_device(&target_id) {
                let mut changed = false;
                if host_dev.proxy_id != apk_rec.proxy_id {
                    host_dev.proxy_id = apk_rec.proxy_id.clone();
                    changed = true;
                }
                if !was_running
                    && !apk_rec.identity_json.is_empty()
                    && host_dev.identity_json != apk_rec.identity_json
                {
                    host_dev.identity_json = apk_rec.identity_json.clone();
                    changed = true;
                }
                if changed {
                    let _ = self.store.update_mobile_device(&host_dev);
                }
            }
            if was_running {
                let upstream = self.resolve_mobile_upstream(&apk_rec.proxy_id)?;
                self.avo.set_upstream(&target_id, upstream)?;
                self.avo
                    .set_badge(&target_id, self.view_badge_for_proxy(&apk_rec.proxy_id));
            }
        } else if device_id.is_empty()
            && !apk_rec.proxy_id.is_empty()
            && let Ok(mut assigned_dev) = self.store.get_mobile_device(&target_id)
            && assigned_dev.proxy_id.is_empty()
        {
            assigned_dev.proxy_id = apk_rec.proxy_id.clone();
            let _ = self.store.update_mobile_device(&assigned_dev);
            if was_running {
                let upstream = self.resolve_mobile_upstream(&apk_rec.proxy_id)?;
                self.avo.set_upstream(&target_id, upstream)?;
                self.avo
                    .set_badge(&target_id, self.view_badge_for_proxy(&apk_rec.proxy_id));
            }
        }

        if !was_running {
            self.start_mobile_device_with_window(&target_id, false).await?;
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
            adb.wait_boot(mobile_engine::adb::BOOT_TIMEOUT).await?;
            let installed = adb
                .shell(&format!("pm path {pkg}"), Duration::from_secs(8))
                .await
                .unwrap_or_default();
            if installed.trim().is_empty() {
                if !apk_rec.file_path.is_empty() && Path::new(&apk_rec.file_path).exists() {
                    adb.install_package(Path::new(&apk_rec.file_path)).await?;
                } else {
                    // Package came from store without a local APK file: open store detail inside VM.
                    let _ = adb
                        .shell(
                            &format!("am start -a android.intent.action.VIEW -d 'market://details?id={pkg}'"),
                            Duration::from_secs(10),
                        )
                        .await;
                    self.avo.show_window(&dev).await?;
                    self.notify("apk");
                    self.notify("mobile");
                    return Ok(());
                }
            } else if apk_rec.version_code > 0
                && !apk_rec.file_path.is_empty()
                && Path::new(&apk_rec.file_path).exists()
            {
                let cur_code = adb
                    .shell(
                        &format!("dumpsys package {pkg} | grep -m1 'versionCode='"),
                        Duration::from_secs(6),
                    )
                    .await
                    .ok()
                    .and_then(|out| {
                        out.split("versionCode=")
                            .nth(1)?
                            .split_whitespace()
                            .next()?
                            .parse::<i64>()
                            .ok()
                    })
                    .unwrap_or(0);
                if cur_code > 0 && cur_code < apk_rec.version_code as i64 {
                    adb.install_package(Path::new(&apk_rec.file_path)).await?;
                }
            }
            let control = mobile_engine::control::Control::new(&adb);
            if !was_running || !control.is_foreground(pkg).await.unwrap_or(false) {
                control.launch_app(pkg, &apk_rec.launch_activity).await?;
            }
        } else {
            return Err(format!("ADB unavailable for device {target_id}"));
        }
        apk_rec.last_open_at = chrono::Utc::now().to_rfc3339();
        let _ = self.store.upsert_mobile_apk(&mut apk_rec);
        if using_host && let Ok(mut g) = self.apk_host_active_pkg.lock() {
            *g = pkg.to_string();
        }
        self.avo.show_window(&dev).await?;
        self.notify("apk");
        self.notify("mobile");
        Ok(())
    }

    pub async fn install_store_apk(&self, inp: &ApkStoreInstallInput) -> Result<MobileAPK, String> {
        self.require_pro()?;
        Self::validate_package_name(&inp.package)?;
        // If already installed on the shared APK Host, import its real binary and metadata.
        if let Some(host_id) = self.apk_host_device_id()
            && let Some(adb) = self.avo.adb_for(&host_id)
            && adb
                .shell(&format!("pm path {}", inp.package), Duration::from_secs(6))
                .await
                .is_ok_and(|out| !out.trim().is_empty())
        {
            return self
                .import_installed_apk(&ApkImportInput {
                    package: inp.package.clone(),
                    device_id: host_id,
                    label: inp.label.clone(),
                    proxy_id: inp.proxy_id.clone(),
                    notes: inp.notes.clone(),
                    orientation: inp.orientation.clone(),
                    identity_template: inp.identity_template.clone(),
                    create_shortcut: inp.create_shortcut,
                })
                .await;
        }

        let mut rec = MobileAPK {
            package: inp.package.clone(),
            label: if inp.label.trim().is_empty() {
                inp.package.clone()
            } else {
                inp.label.trim().to_string()
            },
            orientation: inp.orientation.clone(),
            proxy_id: inp.proxy_id.clone(),
            identity_json: if inp.identity_template.trim().is_empty() {
                String::new()
            } else {
                Self::build_identity_json(&inp.identity_template)
            },
            notes: inp.notes.clone(),
            ..Default::default()
        };
        self.store
            .upsert_mobile_apk(&mut rec)
            .map_err(|e| e.to_string())?;
        if inp.create_shortcut
            && let Ok(sc) = self.create_apk_shortcut(&rec.package)
        {
            rec.shortcut_path = sc;
            let _ = self.store.upsert_mobile_apk(&mut rec);
        }
        self.notify("apk");
        // Launch host VM (with configured proxy) and open Play/Aurora detail page for installation.
        if inp.launch_after {
            self.launch_apk(&rec.package, "").await?;
        }
        Ok(rec)
    }

    pub async fn upgrade_apk(&self, pkg: &str, file_path: &str) -> Result<MobileAPK, String> {
        self.require_pro()?;
        Self::validate_package_name(pkg)?;
        let mut cur = self
            .store
            .get_mobile_apk(pkg)
            .map_err(|e| e.to_string())?;
        let mut local_path = file_path.trim().to_string();

        // When no local file was provided, check if a running device has a newer version we can pull.
        if local_path.is_empty() {
            let chk = self.check_apk_update(pkg).await?;
            if chk.update_available
                && chk.source == "device"
                && !chk.source_device_id.is_empty()
                && let Some(adb) = self.avo.adb_for(&chk.source_device_id)
                && let Ok(pm_out) = adb
                    .shell(&format!("pm path {pkg}"), Duration::from_secs(8))
                    .await
                && let Some(remote) = pm_out
                    .lines()
                    .filter_map(|l| l.trim().strip_prefix("package:"))
                    .next()
            {
                let dir = self.dirs.mobile().join("apks");
                let _ = fs::create_dir_all(&dir);
                let dst = dir.join(format!("{pkg}-{}.apk", chk.latest_code));
                adb.pull(remote, &dst).await?;
                local_path = dst.to_string_lossy().into_owned();
            } else {
                return Err("no newer APK file or device version available to upgrade".into());
            }
        }

        let info = apk::inspect_file(Path::new(&local_path))?;
        if !info.package.is_empty() && info.package != cur.package {
            return Err(format!(
                "APK package mismatch: expected {}, got {}",
                cur.package, info.package
            ));
        }
        // Preserve all user-customized metadata (label, proxy_id, notes, device_id, orientation, identity, shortcut).
        cur.version_name = info.version_name;
        cur.version_code = info.version_code;
        if !info.launch_activity.is_empty() {
            cur.launch_activity = info.launch_activity;
        }
        if !info.abis.is_empty() {
            cur.abis = info.abis;
        }
        if !info.icon_data_url.is_empty() {
            cur.icon_data = info.icon_data_url;
        }
        cur.file_path = local_path.clone();
        self.store
            .upsert_mobile_apk(&mut cur)
            .map_err(|e| e.to_string())?;

        // Install the upgraded APK onto the host VM and any running multi-account VMs for this package.
        let mut target_ids: Vec<String> = Vec::new();
        let primary = if !cur.device_id.is_empty() {
            Some(cur.device_id.clone())
        } else {
            self.apk_host_device_id()
        };
        if let Some(tid) = primary {
            target_ids.push(tid);
        }
        if let Ok(accs) = self.list_apk_accounts(pkg) {
            for acc in accs {
                if !target_ids.contains(&acc.row.device.id) {
                    target_ids.push(acc.row.device.id);
                }
            }
        }
        for tid in target_ids {
            if let Some(adb) = self.avo.adb_for(&tid) {
                adb.install_package(Path::new(&local_path)).await?;
            }
        }
        self.notify("apk");
        Ok(cur)
    }

    pub async fn close_apk_account(&self, pkg: &str, id: &str, stop_host: bool) -> Result<(), String> {
        Self::validate_package_name(pkg)?;
        let _launch = self.lock_mobile_launch(id).await;
        let device = self.store.get_mobile_device(id).map_err(|e| e.to_string())?;
        if device.notes == APK_HOST_NOTES || device.apk_package != pkg {
            return Err("APK account does not match package".into());
        }
        let adb = self.avo.adb_for(id).ok_or("APK account is not running")?;
        mobile_engine::control::Control::new(&adb).stop_app(pkg).await?;
        if stop_host {
            self.stop_mobile_device(id).await?;
        }
        self.notify("apk");
        Ok(())
    }

    pub async fn close_apk(&self, pkg: &str, stop_host: bool) -> Result<(), String> {
        Self::validate_package_name(pkg)?;
        // Only act on the shared APK Host; never kill isolated multi-account clones.
        let Some(host_id) = self.apk_host_device_id() else {
            return Err("APK host is not running".into());
        };
        let Some(adb) = self.avo.adb_for(&host_id) else {
            return Err("APK host is not running".into());
        };
        adb.shell(&format!("am force-stop {pkg}"), Duration::from_secs(5))
            .await?;
        if let Ok(mut g) = self.apk_host_active_pkg.lock()
            && *g == pkg
        {
            g.clear();
        }
        if stop_host {
            self.stop_mobile_device(&host_id).await?;
        }
        self.notify("apk");
        Ok(())
    }

    pub async fn stop_apk_host(&self) -> Result<(), String> {
        if let Some(host_id) = self.apk_host_device_id()
            && self.avo.is_running_or_starting(&host_id)
        {
            self.stop_mobile_device(&host_id).await?;
        }
        if let Ok(mut g) = self.apk_host_active_pkg.lock() {
            g.clear();
        }
        self.notify("apk");
        Ok(())
    }

    pub fn list_trashed_apk_accounts(&self) -> Result<Vec<ApkAccountRow>, String> {
        let devices = self
            .store
            .list_mobile_devices(&ProfileFilter {
                trashed: true,
                ..Default::default()
            })
            .map_err(|e| e.to_string())?;
        let running: HashMap<String, mobile_engine::types::MobileRun> = self
            .avo
            .running_devices()
            .into_iter()
            .map(|r| (r.device_id.clone(), r))
            .collect();
        Ok(devices
            .into_iter()
            .filter(|d| d.notes != APK_HOST_NOTES && !d.apk_package.is_empty())
            .map(|d| {
                let package = d.apk_package.clone();
                let row = self.build_mobile_row(d, &running);
                ApkAccountRow { row, package }
            })
            .collect())
    }

    pub async fn clear_apk_storage(&self, pkg: &str, data: bool) -> Result<(), String> {
        Self::validate_package_name(pkg)?;
        // Only clear storage on the shared APK Host; never wipe multi-account clones.
        let Some(host_id) = self.apk_host_device_id() else {
            return Err("APK host is not running".into());
        };
        let Some(adb) = self.avo.adb_for(&host_id) else {
            return Err("APK host is not running".into());
        };
        let cmd = if data {
            format!("pm clear {pkg}")
        } else {
            format!("rm -rf /data/data/{pkg}/cache /sdcard/Android/data/{pkg}/cache")
        };
        adb.shell(&cmd, Duration::from_secs(10)).await?;
        Ok(())
    }

    pub async fn delete_apk(&self, pkg: &str, uninstall: bool) -> Result<(), String> {
        Self::validate_package_name(pkg)?;
        if uninstall
            && let Some(host_id) = self.apk_host_device_id()
            && let Some(adb) = self.avo.adb_for(&host_id)
        {
            let _ = adb
                .shell(&format!("pm uninstall {pkg}"), Duration::from_secs(15))
                .await;
        }
        self.store
            .delete_mobile_apk(pkg)
            .map_err(|e| e.to_string())?;
        self.notify("apk");
        Ok(())
    }

    pub fn create_apk_shortcut(&self, pkg: &str) -> Result<String, String> {
        Self::validate_package_name(pkg)?;
        let rec = self
            .store
            .get_mobile_apk(pkg)
            .map_err(|e| e.to_string())?;
        let name = if rec.label.is_empty() { pkg } else { &rec.label };
        let safe_name: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() || c == ' ' || c == '-' {
                    c
                } else {
                    '_'
                }
            })
            .collect();
        let desktop = dirs::desktop_dir().unwrap_or_else(|| self.dirs.root.clone());
        let app_dir = desktop.join(format!("{safe_name}.command"));
        let script = format!("#!/bin/bash\nopen -a AnyProfile --args --launch-apk '{pkg}'\n");
        fs::write(&app_dir, script).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&app_dir, fs::Permissions::from_mode(0o755));
        }
        Ok(app_dir.to_string_lossy().into_owned())
    }

    pub async fn download_apk_from_url(&self, raw_url: &str, proxy_id: &str) -> Result<ApkInspect, String> {
        let parsed = url::Url::parse(raw_url.trim()).map_err(|_| "invalid APK URL".to_string())?;
        if parsed.scheme() != "https" && parsed.scheme() != "http" {
            return Err("APK URL must use http or https".into());
        }
        let mut builder = reqwest::Client::builder().timeout(Duration::from_secs(180));
        let mut _relay_guard: Option<netproxy::Relay> = None;
        if !proxy_id.trim().is_empty()
            && let Some(up) = self.resolve_mobile_upstream(proxy_id.trim())?
        {
            let relay = netproxy::Relay::start(up, 0).await?;
            let proxy_url = format!("http://127.0.0.1:{}", relay.port());
            if let Ok(rp) = reqwest::Proxy::all(&proxy_url) {
                builder = builder.proxy(rp);
            }
            _relay_guard = Some(relay);
        }
        let client = builder.build().map_err(|e| e.to_string())?;
        let resp = client
            .get(parsed)
            .send()
            .await
            .map_err(|e| format!("download apk: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("download apk failed: HTTP {}", resp.status()));
        }
        let dir = self.dirs.mobile().join("apks");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let path = dir.join(format!("download-{}.apk", Self::random_id()));
        let mut file = fs::File::create(&path).map_err(|e| e.to_string())?;
        let mut stream = resp.bytes_stream();
        let mut magic = Vec::with_capacity(4);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| {
                let _ = fs::remove_file(&path);
                e.to_string()
            })?;
            if magic.len() < 4 {
                let need = 4 - magic.len();
                magic.extend_from_slice(&chunk[..chunk.len().min(need)]);
            }
            file.write_all(&chunk).map_err(|e| {
                let _ = fs::remove_file(&path);
                e.to_string()
            })?;
        }
        if magic.len() < 4 || &magic[..4] != b"PK\x03\x04" {
            let _ = fs::remove_file(&path);
            return Err("downloaded file is not a valid APK/XAPK zip archive".into());
        }
        self.inspect_apk(&path)
    }

    pub async fn search_apk_store(
        &self,
        query: &str,
        proxy_id: &str,
    ) -> Result<Vec<ApkStoreApp>, String> {
        let q = query.trim();
        if q.is_empty() {
            return Ok(Vec::new());
        }
        let mut builder = reqwest::Client::builder()
            .user_agent("Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .timeout(Duration::from_secs(15));
        let mut _relay_guard: Option<netproxy::Relay> = None;
        if !proxy_id.trim().is_empty()
            && let Some(up) = self.resolve_mobile_upstream(proxy_id.trim())?
        {
            let relay = netproxy::Relay::start(up, 0).await?;
            if let Ok(rp) = reqwest::Proxy::all(format!("http://127.0.0.1:{}", relay.port())) {
                builder = builder.proxy(rp);
            }
            _relay_guard = Some(relay);
        }
        let client = builder.build().map_err(|e| e.to_string())?;
        let enc: String = url::form_urlencoded::byte_serialize(q.as_bytes()).collect();
        let url = format!("https://play.google.com/store/search?q={enc}&c=apps&hl=en&gl=US");
        let html = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("APK store search failed: {e}"))?
            .text()
            .await
            .map_err(|e| e.to_string())?;

        let re = regex::Regex::new(r#"/store/apps/details\?id=([A-Za-z0-9._]+)"#).unwrap();
        let mut seen = HashSet::new();
        let mut apps = Vec::new();
        for cap in re.captures_iter(&html) {
            let pkg = cap[1].to_string();
            if Self::validate_package_name(&pkg).is_ok() && seen.insert(pkg.clone()) {
                apps.push(ApkStoreApp {
                    title: pkg.split('.').next_back().unwrap_or(&pkg).to_string(),
                    package: pkg,
                    developer: String::new(),
                    icon_url: String::new(),
                    rating: String::new(),
                    category: String::new(),
                });
                if apps.len() >= 20 {
                    break;
                }
            }
        }
        Ok(apps)
    }

    pub async fn check_apk_update(&self, pkg: &str) -> Result<ApkUpdateCheck, String> {
        Self::validate_package_name(pkg)?;
        let cur = self
            .store
            .get_mobile_apk(pkg)
            .map_err(|e| e.to_string())?;
        let mut latest_ver = cur.version_name.clone();
        let mut latest_code = cur.version_code as i64;
        let mut source = String::new();
        let mut source_device_id = String::new();

        // Check running devices first for a newer installed version of the same package.
        for run in self.avo.running_devices() {
            if let Some(adb) = self.avo.adb_for(&run.device_id)
                && let Ok(out) = adb
                    .shell(&format!("dumpsys package {pkg} | grep -E 'versionCode|versionName'"), Duration::from_secs(5))
                    .await
            {
                let mut vcode = 0i64;
                let mut vname = String::new();
                for line in out.lines() {
                    if let Some(rest) = line.split("versionCode=").nth(1)
                        && let Some(num) = rest.split_whitespace().next()
                        && let Ok(c) = num.parse::<i64>()
                    {
                        vcode = c;
                    }
                    if let Some(rest) = line.split("versionName=").nth(1) {
                        vname = rest.trim().to_string();
                    }
                }
                if vcode > latest_code {
                    latest_code = vcode;
                    if !vname.is_empty() {
                        latest_ver = vname;
                    }
                    source = "device".into();
                    source_device_id = run.device_id;
                }
            }
        }

        Ok(ApkUpdateCheck {
            package: cur.package,
            current_version: cur.version_name,
            current_code: cur.version_code as i64,
            latest_version: latest_ver,
            latest_code,
            update_available: latest_code > cur.version_code as i64,
            source,
            source_device_id,
        })
    }

    pub async fn list_uncataloged_apks(&self, device_id: &str) -> Result<Vec<UncatalogedApk>, String> {
        let resolved_id = if device_id.trim().is_empty() {
            let Some(host_id) = self.apk_host_device_id() else {
                return Ok(Vec::new());
            };
            host_id
        } else {
            device_id.trim().to_string()
        };
        let Some(adb) = self.avo.adb_for(&resolved_id) else {
            return Ok(Vec::new());
        };
        let out = adb
            .shell("pm list packages -3", Duration::from_secs(10))
            .await?;
        let cataloged: HashSet<String> = self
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
                res.push(UncatalogedApk {
                    package: pkg.to_string(),
                    device_id: resolved_id.clone(),
                });
            }
        }
        Ok(res)
    }

    pub async fn import_installed_apk(&self, inp: &ApkImportInput) -> Result<MobileAPK, String> {
        Self::validate_package_name(&inp.package)?;
        let mut file_path = String::new();
        let mut version_name = String::new();
        let mut version_code = 0i32;
        let mut launch_activity = String::new();
        let mut abis = Vec::new();
        let mut icon_data = String::new();
        let mut label = inp.label.trim().to_string();

        if !inp.device_id.is_empty()
            && let Some(adb) = self.avo.adb_for(&inp.device_id)
            && let Ok(pm_out) = adb
                .shell(&format!("pm path {}", inp.package), Duration::from_secs(8))
                .await
            && let Some(remote_apk) = pm_out
                .lines()
                .filter_map(|l| l.trim().strip_prefix("package:"))
                .next()
        {
            let dir = self.dirs.mobile().join("apks");
            let _ = fs::create_dir_all(&dir);
            let local = dir.join(format!("{}.apk", inp.package));
            if adb.pull(remote_apk, &local).await.is_ok() {
                file_path = local.to_string_lossy().into_owned();
                if let Ok(info) = apk::inspect_file(&local) {
                    if label.is_empty() && !info.label.is_empty() {
                        label = info.label;
                    }
                    version_name = info.version_name;
                    version_code = info.version_code;
                    launch_activity = info.launch_activity;
                    abis = info.abis;
                    icon_data = info.icon_data_url;
                }
            }
        }
        if label.is_empty() {
            label = inp.package.clone();
        }
        let identity_json = if inp.identity_template.trim().is_empty() {
            String::new()
        } else {
            Self::build_identity_json(&inp.identity_template)
        };
        let mut rec = MobileAPK {
            package: inp.package.clone(),
            label,
            version_name,
            version_code,
            launch_activity,
            orientation: inp.orientation.clone(),
            abis,
            file_path,
            icon_data,
            device_id: inp.device_id.clone(),
            proxy_id: inp.proxy_id.clone(),
            identity_json,
            notes: inp.notes.clone(),
            ..Default::default()
        };
        self.store
            .upsert_mobile_apk(&mut rec)
            .map_err(|e| e.to_string())?;
        if inp.create_shortcut
            && let Ok(sc) = self.create_apk_shortcut(&rec.package)
        {
            rec.shortcut_path = sc;
            let _ = self.store.upsert_mobile_apk(&mut rec);
        }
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
            self.avo.set_badge(&d.id, self.view_badge_for_proxy(&d.proxy_id));
        }
        self.notify("mobile");
        if !d.apk_package.is_empty() {
            self.notify("apk");
        }
        Ok(())
    }

    pub(crate) fn resolve_mobile_upstream(
        &self,
        proxy_id: &str,
    ) -> Result<Option<netproxy::Upstream>, String> {
        if proxy_id.is_empty() {
            return Ok(None);
        }
        let px = self
            .store
            .get_proxy(proxy_id)
            .map_err(|e| e.to_string())?;
        let pass = match self.secrets.get(SERVICE_PROXY, &px.id) {
            Ok(b) => {
                String::from_utf8(b).map_err(|e| format!("invalid proxy password utf8: {e}"))?
            }
            Err(StorageError::SecretNotFound) => String::new(),
            Err(e) => return Err(format!("read proxy secret: {e}")),
        };
        Ok(Some(netproxy::Upstream {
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
        let next = if cur.trim() == "1" {
            "portrait"
        } else {
            "landscape"
        };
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
        reset_google_ids: bool,
    ) -> Result<Vec<MobileDevice>, String> {
        self.require_pro()?;
        if self.avo.is_running_or_starting(source_id) {
            return Err("mobile_running: close the source device before cloning its disk".into());
        }
        let src = self
            .store
            .get_mobile_device(source_id)
            .map_err(|e| e.to_string())?;
        let mut out = Vec::new();
        let n = count.clamp(1, 50);
        for i in 1..=n {
            let name = if n == 1 && !base_name.trim().is_empty() {
                base_name.trim().to_string()
            } else if !base_name.trim().is_empty() {
                format!("{} #{i}", base_name.trim())
            } else {
                format!("{} (copy {i})", src.name)
            };
            let identity_json = if reset_google_ids {
                Self::build_identity_json("random")
            } else {
                src.identity_json.clone()
            };
            let play_protect_json = if reset_google_ids {
                String::new()
            } else {
                src.play_protect_json.clone()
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
                identity_json,
                play_protect_json,
                apk_package: src.apk_package.clone(),
                image_version: src.image_version.clone(),
                notes: src.notes.clone(),
                tags: src.tags.clone(),
                ..Default::default()
            };
            self.store
                .create_mobile_device(&mut dst)
                .map_err(|e| e.to_string())?;
            if let Err(e) = self.avo.clone_instance(&src.id, &dst.id) {
                let _ = self.store.purge_mobile_device(&dst.id);
                return Err(format!("clone device disk: {e}"));
            }
            if reset_google_ids {
                let marker = self.dirs.mobile_device(&dst.id).join("inst/.reset_google_ids");
                let _ = fs::write(marker, b"1");
            }
            out.push(dst);
        }
        self.notify("mobile");
        Ok(out)
    }

    pub async fn reset_mobile_device(&self, id: &str, mode: &str) -> Result<(), String> {
        if mode == "soft" {
            let adb = self
                .avo
                .adb_for(id)
                .ok_or_else(|| "device must be running for a soft reset".to_string())?;
            let _ = adb
                .shell(
                    "pm clear com.google.android.gms; pm clear com.android.vending; settings put secure android_id $(head -c 8 /dev/urandom | od -An -tx1 | tr -d ' \\n')",
                    Duration::from_secs(15),
                )
                .await;
        } else {
            if self.avo.is_running_or_starting(id) {
                self.stop_mobile_device(id).await?;
            }
            let _ = fs::remove_dir_all(self.dirs.mobile_device(id).join("inst"));
        }
        if let Ok(mut dev) = self.store.get_mobile_device(id) {
            dev.play_protect_json.clear();
            let _ = self.store.update_mobile_device(&dev);
        }
        self.notify("mobile");
        Ok(())
    }

    pub fn backup_mobile_device(&self, id: &str) -> Result<(), String> {
        if self.avo.is_running_or_starting(id) {
            return Err("mobile_running: close the device before backing it up".into());
        }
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

    pub async fn sync_mobile_shared_folder(&self, id: &str, direction: &str) -> Result<usize, String> {
        let adb = self
            .avo
            .adb_for(id)
            .ok_or_else(|| format!("device {id} is not running"))?;
        let host_dir = self.avo.shared_dir(id);
        fs::create_dir_all(&host_dir).map_err(|e| e.to_string())?;
        let remote_dir = "/sdcard/Download/AnyProfile";
        let _ = adb
            .shell(&format!("mkdir -p {remote_dir}"), Duration::from_secs(5))
            .await;

        let mut count = 0usize;
        if direction == "pull" {
            let listing = adb
                .shell(&format!("ls -1 {remote_dir} 2>/dev/null"), Duration::from_secs(8))
                .await
                .unwrap_or_default();
            for name in listing.lines().map(str::trim).filter(|s| !s.is_empty() && !s.contains('/')) {
                let remote = format!("{remote_dir}/{name}");
                let local = host_dir.join(name);
                if adb.pull(&remote, &local).await.is_ok() {
                    count += 1;
                }
            }
        } else if let Ok(entries) = fs::read_dir(&host_dir) {
            for ent in entries.flatten() {
                if ent.path().is_file()
                    && let Some(name) = ent.file_name().to_str()
                {
                    let remote = format!("{remote_dir}/{name}");
                    if adb.push(&ent.path(), &remote).await.is_ok() {
                        count += 1;
                    }
                }
            }
        }
        Ok(count)
    }

    pub async fn verify_play_protect(&self, id: &str) -> Result<PlayProtectInfo, String> {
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
        let gsf_id = gsf.trim().to_string();
        let now = chrono::Utc::now().timestamp();
        let info = PlayProtectInfo {
            status: if gsf_id.is_empty() {
                "uncertified".into()
            } else {
                "certified".into()
            },
            kind: "local".into(),
            gsf_id,
            issued_at: None,
            expires_at: None,
            checked_at: Some(now),
            registration_url: PLAY_PROTECT_REG_URL.into(),
        };
        if let Ok(mut dev) = self.store.get_mobile_device(id)
            && let Ok(json_str) = serde_json::to_string(&info)
        {
            dev.play_protect_json = json_str;
            let _ = self.store.update_mobile_device(&dev);
            self.notify("mobile");
        }
        Ok(info)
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
        if let Ok(mut dev) = self.store.get_mobile_device(id) {
            dev.play_protect_json.clear();
            let _ = self.store.update_mobile_device(&dev);
            self.notify("mobile");
        }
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
            match ev.kind.as_str() {
                "touch" => match ev.phase.as_str() {
                    "down" => {
                        rec.pending_down = Some((now, ev.rx, ev.ry));
                    }
                    "up" => {
                        let delay_ms = now.duration_since(rec.last_event_at).as_millis() as i64;
                        rec.last_event_at = now;
                        if let Some((down_at, x1, y1)) = rec.pending_down.take() {
                            let dur = now.duration_since(down_at).as_millis() as i64;
                            let dist = ((ev.rx - x1).powi(2) + (ev.ry - y1).powi(2)).sqrt();
                            if dist > 0.025 {
                                rec.steps.push(MacroStep {
                                    kind: "swipe".into(),
                                    delay_ms,
                                    rx: Some(x1),
                                    ry: Some(y1),
                                    rx2: Some(ev.rx),
                                    ry2: Some(ev.ry),
                                    duration_ms: Some(dur.clamp(50, 3000)),
                                    key: None,
                                    selector: None,
                                });
                            } else {
                                rec.steps.push(MacroStep {
                                    kind: "tap".into(),
                                    delay_ms,
                                    rx: Some(ev.rx),
                                    ry: Some(ev.ry),
                                    rx2: None,
                                    ry2: None,
                                    duration_ms: None,
                                    key: None,
                                    selector: None,
                                });
                            }
                        }
                    }
                    _ => {}
                },
                "key" if ev.down => {
                    let delay_ms = now.duration_since(rec.last_event_at).as_millis() as i64;
                    rec.last_event_at = now;
                    let key_label = if !ev.text.is_empty() {
                        ev.text.clone()
                    } else {
                        ev.code.to_string()
                    };
                    rec.steps.push(MacroStep {
                        kind: "key".into(),
                        delay_ms,
                        rx: None,
                        ry: None,
                        rx2: None,
                        ry2: None,
                        duration_ms: None,
                        key: Some(key_label),
                        selector: None,
                    });
                }
                _ => {}
            }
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
            pending_down: None,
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

    pub fn append_macro_step(
        &self,
        macro_id_or_name: &str,
        step: MacroStep,
    ) -> Result<MacroScript, String> {
        let mut list = self.list_mobile_macros();
        let target = macro_id_or_name.trim();
        let mut script = if let Some(found) = list
            .drain(..)
            .find(|m| m.id == target || (!target.is_empty() && m.name == target))
        {
            found
        } else {
            MacroScript {
                id: Self::random_id(),
                name: if target.is_empty() {
                    "Inspector Macro".into()
                } else {
                    target.to_string()
                },
                created_at: chrono::Utc::now().to_rfc3339(),
                steps: Vec::new(),
            }
        };
        script.steps.push(step);
        self.save_mobile_macro(&script)?;
        Ok(script)
    }

    pub async fn inspect_mobile_ui(
        &self,
        device_id: &str,
    ) -> Result<mobile_engine::snapshot::SnapshotDoc, String> {
        let adb = self
            .avo
            .adb_for(device_id)
            .ok_or_else(|| format!("device {device_id} not running"))?;
        let xml = mobile_engine::control::Control::new(&adb)
            .dump_ui_xml()
            .await?;
        Ok(mobile_engine::snapshot::SnapshotDoc::parse_xml(&xml))
    }

    pub async fn install_apk_batch(
        &self,
        device_ids: &[String],
        apk_path: &Path,
    ) -> Vec<BatchInstallItem> {
        use futures_util::StreamExt;
        let sem = Arc::new(tokio::sync::Semaphore::new(2));
        let pkg_hint = mobile_engine::apk::inspect_file(apk_path)
            .ok()
            .filter(|i| !i.is_split_bundle && !i.package.is_empty())
            .map(|i| i.package);
        let items: Vec<(usize, BatchInstallItem)> = futures_util::stream::iter(
            device_ids.iter().cloned().enumerate(),
        )
        .map(|(idx, id)| {
            let sem = Arc::clone(&sem);
            let pkg_hint = pkg_hint.clone();
            let path = apk_path.to_path_buf();
            async move {
                let name = self
                    .store
                    .get_mobile_device(&id)
                    .map(|d| d.name)
                    .unwrap_or_else(|_| id.clone());
                let Some(adb) = self.avo.adb_for(&id) else {
                    return (
                        idx,
                        BatchInstallItem {
                            device_id: id,
                            device_name: name,
                            status: "failed".into(),
                            error: "device not running".into(),
                        },
                    );
                };
                let Ok(_permit) = sem.acquire_owned().await else {
                    return (
                        idx,
                        BatchInstallItem {
                            device_id: id,
                            device_name: name,
                            status: "failed".into(),
                            error: "install queue closed".into(),
                        },
                    );
                };
                let item = match adb.install_package_dedup(&path, pkg_hint.as_deref()).await {
                    Ok(mobile_engine::adb::InstallOutcome::Installed) => BatchInstallItem {
                        device_id: id,
                        device_name: name,
                        status: "installed".into(),
                        error: String::new(),
                    },
                    Ok(mobile_engine::adb::InstallOutcome::Unchanged) => BatchInstallItem {
                        device_id: id,
                        device_name: name,
                        status: "unchanged".into(),
                        error: String::new(),
                    },
                    Err(e) => BatchInstallItem {
                        device_id: id,
                        device_name: name,
                        status: "failed".into(),
                        error: e,
                    },
                };
                (idx, item)
            }
        })
        .buffer_unordered(4)
        .collect()
        .await;
        let mut sorted = items;
        sorted.sort_by_key(|(idx, _)| *idx);
        sorted.into_iter().map(|(_, item)| item).collect()
    }

    pub async fn run_mobile_macro(
        &self,
        macro_id: &str,
        device_ids: &[String],
        opts: PlayOptions,
    ) -> Result<mobile_engine::realtime::EvidenceRun, String> {
        use futures_util::StreamExt;
        let script = self
            .list_mobile_macros()
            .into_iter()
            .find(|m| m.id == macro_id)
            .ok_or_else(|| format!("macro {macro_id} not found"))?;
        let loops = opts.loops.max(1) as usize;
        let speed = if opts.speed > 0.0 {
            opts.speed.clamp(0.25, 4.0)
        } else {
            1.0
        };
        let width = if opts.parallelism == 0 {
            2
        } else {
            opts.parallelism.clamp(1, 8)
        };
        self.macro_cancel.store(false, Ordering::SeqCst);

        let mut indexed: Vec<(usize, mobile_engine::realtime::EvidenceItem)> =
            futures_util::stream::iter(device_ids.iter().cloned().enumerate())
                .map(|(idx, dev_id)| {
                    let steps = script.steps.clone();
                    let cancel = Arc::clone(&self.macro_cancel);
                    let avo = Arc::clone(&self.avo);
                    let realtime = Arc::clone(&self.realtime);
                    let dev = self.store.get_mobile_device(&dev_id).ok();
                    let dev_name = dev
                        .as_ref()
                        .map(|d| d.name.clone())
                        .unwrap_or_else(|| dev_id.clone());
                    let (base_w, base_h) = dev
                        .map(|d| (d.screen_w.max(480), d.screen_h.max(854)))
                        .unwrap_or((780, 1688));
                    let (w, h) = if avo.is_landscape(&dev_id) {
                        (base_h, base_w)
                    } else {
                        (base_w, base_h)
                    };
                    async move {
                        let started = std::time::Instant::now();
                        let Some(adb) = avo.adb_for(&dev_id) else {
                            return (
                                idx,
                                mobile_engine::realtime::EvidenceItem {
                                    device_id: dev_id,
                                    device_name: dev_name,
                                    status: "unavailable".into(),
                                    error_code: "DEVICE_OFFLINE".into(),
                                    error: "device not running".into(),
                                    screenshot: String::new(),
                                    logcat: String::new(),
                                    steps_run: 0,
                                    elapsed_ms: 0,
                                },
                            );
                        };
                        let ctl = mobile_engine::control::Control::new(&adb);
                        let mut ran = 0usize;
                        let mut status = "ok".to_string();
                        let mut err_code = String::new();
                        let mut err_msg = String::new();
                        'outer: for _ in 0..loops {
                            for step in &steps {
                                if cancel.load(Ordering::SeqCst) {
                                    status = "cancelled".into();
                                    err_code = "CANCELLED".into();
                                    break 'outer;
                                }
                                if realtime.is_manual_control(&dev_id) {
                                    status = "blocked".into();
                                    err_code = "MANUAL_CONTROL".into();
                                    err_msg = "device is held under human takeover".into();
                                    break 'outer;
                                }
                                if step.delay_ms > 0 {
                                    let scaled = ((step.delay_ms as f64) / speed).round() as u64;
                                    if scaled > 0 {
                                        tokio::time::sleep(Duration::from_millis(scaled)).await;
                                    }
                                }
                                if cancel.load(Ordering::SeqCst) {
                                    status = "cancelled".into();
                                    err_code = "CANCELLED".into();
                                    break 'outer;
                                }
                                let step_res: Result<(), String> = match step.kind.as_str() {
                                    "tap" => {
                                        if let Some(ref sel) = step.selector {
                                            match ctl.dump_ui_xml().await {
                                                Ok(xml) => {
                                                    let doc = mobile_engine::snapshot::SnapshotDoc::parse_xml(&xml);
                                                    match doc.resolve(sel, true) {
                                                        Ok(node) => {
                                                            let (cx, cy) = node.center();
                                                            ctl.tap(cx, cy).await
                                                        }
                                                        Err(e) => {
                                                            err_code = e.code().into();
                                                            Err(e.message())
                                                        }
                                                    }
                                                }
                                                Err(e) => Err(e),
                                            }
                                        } else {
                                            let x = (step.rx.unwrap_or(0.5) * w as f64).round() as i32;
                                            let y = (step.ry.unwrap_or(0.5) * h as f64).round() as i32;
                                            ctl.tap(x, y).await
                                        }
                                    }
                                    "swipe" => {
                                        let x1 = (step.rx.unwrap_or(0.5) * w as f64).round() as i32;
                                        let y1 = (step.ry.unwrap_or(0.5) * h as f64).round() as i32;
                                        let x2 = (step.rx2.unwrap_or(0.5) * w as f64).round() as i32;
                                        let y2 = (step.ry2.unwrap_or(0.5) * h as f64).round() as i32;
                                        let dur = step.duration_ms.unwrap_or(300).clamp(50, 10_000) as u32;
                                        ctl.swipe(x1, y1, x2, y2, dur).await
                                    }
                                    "key" => {
                                        if let Some(ref k) = step.key {
                                            ctl.press_key(k).await
                                        } else {
                                            Ok(())
                                        }
                                    }
                                    _ => Ok(()),
                                };
                                if let Err(e) = step_res {
                                    status = "failed".into();
                                    if err_code.is_empty() {
                                        err_code = "EXECUTION_FAILED".into();
                                    }
                                    err_msg = e;
                                    break 'outer;
                                }
                                ran += 1;
                            }
                        }
                        let (screenshot, logcat) = if status == "failed" {
                            let shot = self
                                .mobile_thumbnail(&dev_id, String::new())
                                .await
                                .map(|(_, s)| s)
                                .unwrap_or_default();
                            let log = adb
                                .shell("logcat -d -t 60", Duration::from_secs(4))
                                .await
                                .map(|s| {
                                    mobile_engine::realtime::truncate_tail_utf8(
                                        &s,
                                        mobile_engine::realtime::MAX_LOGCAT_BYTES,
                                    )
                                })
                                .unwrap_or_default();
                            (shot, log)
                        } else {
                            (String::new(), String::new())
                        };
                        (
                            idx,
                            mobile_engine::realtime::EvidenceItem {
                                device_id: dev_id,
                                device_name: dev_name,
                                status,
                                error_code: err_code,
                                error: err_msg,
                                screenshot,
                                logcat,
                                steps_run: ran,
                                elapsed_ms: started.elapsed().as_millis() as u64,
                            },
                        )
                    }
                })
                .buffer_unordered(width)
                .collect()
                .await;
        indexed.sort_by_key(|(idx, _)| *idx);
        let items = indexed.into_iter().map(|(_, item)| item).collect();
        let run = self.realtime.record_evidence_run(
            mobile_engine::realtime::EvidenceRun {
                id: String::new(),
                name: format!("Macro: {}", script.name),
                started_at_ms: 0,
                items,
            },
        );
        Ok(run)
    }

    pub fn stop_mobile_macro(&self) {
        self.macro_cancel.store(true, Ordering::SeqCst);
    }

    pub fn save_mobile_macro(&self, script: &MacroScript) -> Result<(), String> {
        let p = self.macros_dir().join(format!("{}.json", script.id));
        let raw = serde_json::to_vec_pretty(script).map_err(|e| e.to_string())?;
        fs::write(p, raw).map_err(|e| e.to_string())
    }

    pub fn delete_mobile_macro(&self, id: &str) -> Result<(), String> {
        if !is_safe_id(id) {
            return Err("invalid macro id".into());
        }
        let p = self.macros_dir().join(format!("{id}.json"));
        if p.exists() {
            fs::remove_file(p).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    pub fn start_mobile_sync(
        &self,
        master: &str,
        followers: Vec<String>,
        jitter: Jitter,
    ) -> SyncStatus {
        let sj = SyncJitter {
            enabled: jitter.enabled,
            delay_min_ms: jitter.delay_min_ms.max(0),
            delay_max_ms: jitter.delay_max_ms.max(jitter.delay_min_ms.max(0)),
            offset_px: jitter.offset_px.clamp(0, 64),
        };
        self.sync.start(master.to_string(), followers.clone(), sj);
        self.avo.set_sync_role(master, "master", followers.len());
        for f in &followers {
            self.avo.set_sync_role(f, "slave", followers.len());
        }
        self.mobile_sync_status()
    }

    pub fn stop_mobile_sync(&self) -> SyncStatus {
        if let Some((master, followers)) = self.sync.stop_and_take() {
            self.avo.set_sync_role(&master, "", 0);
            for f in followers {
                self.avo.set_sync_role(&f, "", 0);
            }
        }
        self.mobile_sync_status()
    }

    pub fn mobile_sync_status(&self) -> SyncStatus {
        let (active, master_id, followers, sj) = self.sync.status();
        SyncStatus {
            active,
            master_id,
            followers,
            jitter: Jitter {
                enabled: sj.enabled,
                delay_min_ms: sj.delay_min_ms,
                delay_max_ms: sj.delay_max_ms,
                offset_px: sj.offset_px,
            },
        }
    }

    pub fn mirror_master_input(self: &Arc<Self>, device_id: &str, ev: ViewInputEvent) {
        let Some((followers, jitter)) = self.sync.targets_for(device_id) else {
            return;
        };
        for follower in followers {
            let avo = Arc::clone(&self.avo);
            let mut ev_clone = ev.clone();
            let jitter = jitter.clone();
            tokio::spawn(async move {
                if jitter.enabled {
                    let mut rnd = [0u8; 4];
                    let _ = getrandom::getrandom(&mut rnd);
                    let r0 = u16::from_le_bytes([rnd[0], rnd[1]]) as i64;
                    let r1 = rnd[2] as i32;
                    let r2 = rnd[3] as i32;
                    let min_ms = jitter.delay_min_ms.max(0);
                    let max_ms = jitter.delay_max_ms.max(min_ms);
                    let span = (max_ms - min_ms).max(1);
                    let delay = (min_ms + (r0 % span)) as u64;
                    if delay > 0 {
                        tokio::time::sleep(Duration::from_millis(delay)).await;
                    }
                    if jitter.offset_px > 0 && ev_clone.rx > 0.0 && ev_clone.ry > 0.0 {
                        // Convert pixel offset to normalized screen fraction (approx 1080p reference).
                        let dx = (((r1 % (2 * jitter.offset_px + 1)) - jitter.offset_px) as f64) / 1080.0;
                        let dy = (((r2 % (2 * jitter.offset_px + 1)) - jitter.offset_px) as f64) / 1920.0;
                        ev_clone.rx = (ev_clone.rx + dx).clamp(0.0, 1.0);
                        ev_clone.ry = (ev_clone.ry + dy).clamp(0.0, 1.0);
                    }
                }
                avo.send_view_input(&follower, &ev_clone);
            });
        }
    }

    // --- Media Tool (yt-dlp) ---

    pub fn media_tool_status(&self) -> MediaToolStatus {
        let managed_dir = self.dirs.tools();
        let default_dir = dirs::download_dir()
            .unwrap_or_else(|| self.dirs.uploads())
            .to_string_lossy()
            .into_owned();
        let ffmpeg = find_binary("ffmpeg", Some(&managed_dir)).is_some();
        if let Some((bin, managed)) = find_binary("yt-dlp", Some(&managed_dir)) {
            let ok = Command::new(&bin)
                .arg("--version")
                .output()
                .is_ok_and(|o| o.status.success());
            if ok {
                return MediaToolStatus {
                    installed: true,
                    managed,
                    path: bin.to_string_lossy().into_owned(),
                    ffmpeg,
                    default_dir,
                };
            }
        }
        MediaToolStatus {
            installed: false,
            managed: false,
            path: String::new(),
            ffmpeg,
            default_dir,
        }
    }

    pub async fn install_media_tool(&self) -> Result<MediaToolStatus, String> {
        let asset = if cfg!(target_os = "macos") {
            "yt-dlp_macos"
        } else if cfg!(target_os = "windows") {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        };
        let url = format!("https://github.com/yt-dlp/yt-dlp/releases/latest/download/{asset}");
        let client = reqwest::Client::builder()
            .user_agent(format!("AnyProfile/{}", self.version))
            .timeout(Duration::from_secs(120))
            .build()
            .map_err(|e| e.to_string())?;
        let resp = client
            .get(&url)
            .send()
            .await
            .map_err(|e| format!("download yt-dlp: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("download yt-dlp failed: HTTP {}", resp.status()));
        }
        let dir = self.dirs.tools();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let bin_name = if cfg!(target_os = "windows") {
            "yt-dlp.exe"
        } else {
            "yt-dlp"
        };
        let dst = dir.join(bin_name);
        let tmp = dir.join(format!(".{bin_name}.tmp-{}", Self::random_id()));
        let mut f = fs::File::create(&tmp).map_err(|e| e.to_string())?;
        let mut stream = resp.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|e| {
                let _ = fs::remove_file(&tmp);
                e.to_string()
            })?;
            f.write_all(&chunk).map_err(|e| {
                let _ = fs::remove_file(&tmp);
                e.to_string()
            })?;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = f.set_permissions(fs::Permissions::from_mode(0o755));
        }
        drop(f);
        fs::rename(&tmp, &dst).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            e.to_string()
        })?;
        let st = self.media_tool_status();
        if !st.installed {
            return Err("downloaded yt-dlp binary failed --version check".into());
        }
        Ok(st)
    }

    pub async fn download_media(
        &self,
        req: &MediaDownloadRequest,
    ) -> Result<MediaDownloadResult, String> {
        let clean_url = req.url.trim();
        let parsed = url::Url::parse(clean_url).map_err(|_| "media URL must be valid http/https".to_string())?;
        if (parsed.scheme() != "http" && parsed.scheme() != "https") || parsed.host_str().is_none()
        {
            return Err("media URL must use http or https with a valid host".into());
        }
        let status = self.media_tool_status();
        if !status.installed {
            return Err("yt-dlp is not installed".into());
        }
        let out_dir_path = if req.out_dir.trim().is_empty() {
            PathBuf::from(&status.default_dir)
        } else {
            PathBuf::from(req.out_dir.trim())
        };
        fs::create_dir_all(&out_dir_path).map_err(|e| e.to_string())?;

        let mut args: Vec<String> = Vec::new();
        if !req.playlist {
            args.push("--no-playlist".into());
        }
        match req.format.trim() {
            "" | "best" => {}
            "mp4" => {
                args.extend([
                    "-f".into(),
                    "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b".into(),
                    "--merge-output-format".into(),
                    "mp4".into(),
                ]);
            }
            "audio" => {
                args.extend([
                    "-x".into(),
                    "--audio-format".into(),
                    "mp3".into(),
                ]);
            }
            custom => {
                if custom.starts_with('-') || custom.contains(['\r', '\n', '\0']) {
                    return Err("invalid media format selector".into());
                }
                args.extend(["-f".into(), custom.to_string()]);
            }
        }

        let mut used_profile = String::new();
        let mut used_cookies = false;
        let mut used_proxy = false;
        let mut _relay_guard: Option<netproxy::Relay> = None;
        let mut tmp_cookie_file: Option<PathBuf> = None;

        if !req.profile.trim().is_empty() {
            let pid = self.resolve_profile_id(req.profile.trim())?;
            let prof = self.store.get_profile(&pid).map_err(|e| e.to_string())?;
            used_profile = prof.name.clone();

            // Route yt-dlp through a local proxy relay so proxy credentials never leak in argv and real IP stays hidden.
            if !prof.proxy_id.is_empty()
                && let Some(up) = self.resolve_mobile_upstream(&prof.proxy_id)?
            {
                let relay = netproxy::Relay::start(up, 0).await?;
                args.extend(["--proxy".into(), format!("http://127.0.0.1:{}", relay.port())]);
                _relay_guard = Some(relay);
                used_proxy = true;
            }

            // Export live cookies from the profile into a 0600 Netscape cookies.txt when running.
            if let Some(conn) = self.launcher.pipe(&pid)
                && let Ok(resp) = conn
                    .call("", "Storage.getCookies", Some(json!({})), Duration::from_secs(10))
                    .await
                && let Some(list) = resp.get("cookies").and_then(Value::as_array)
            {
                let mut netscape = String::from("# Netscape HTTP Cookie File\n");
                for c in list {
                    let domain = c.get("domain").and_then(Value::as_str).unwrap_or_default();
                    let name = c.get("name").and_then(Value::as_str).unwrap_or_default();
                    let value = c.get("value").and_then(Value::as_str).unwrap_or_default();
                    if domain.is_empty() || name.is_empty() {
                        continue;
                    }
                    let include_sub = if domain.starts_with('.') { "TRUE" } else { "FALSE" };
                    let path = c.get("path").and_then(Value::as_str).unwrap_or("/");
                    let secure = if c.get("secure").and_then(Value::as_bool).unwrap_or(false) {
                        "TRUE"
                    } else {
                        "FALSE"
                    };
                    let exp = c
                        .get("expires")
                        .and_then(Value::as_f64)
                        .map(|v| v.max(0.0) as i64)
                        .unwrap_or(0);
                    netscape.push_str(&format!(
                        "{domain}\t{include_sub}\t{path}\t{secure}\t{exp}\t{name}\t{value}\n"
                    ));
                }
                let ck_path = std::env::temp_dir()
                    .join(format!("ap-media-cookies-{}.txt", Self::random_id()));
                if write_file_atomic_0600(&ck_path, netscape.as_bytes()).is_ok() {
                    args.extend(["--cookies".into(), ck_path.to_string_lossy().into_owned()]);
                    tmp_cookie_file = Some(ck_path);
                    used_cookies = true;
                }
            }
        }

        let out_tpl = out_dir_path.join("%(title)s.%(ext)s");
        args.extend([
            "-o".into(),
            out_tpl.to_string_lossy().into_owned(),
            "--print".into(),
            "after_move:ANYPROFILE_FILE:%(filepath)s".into(),
            "--print".into(),
            "ANYPROFILE_META:%(extractor)s\t%(title)s".into(),
            // End-of-options separator prevents URL argument injection.
            "--".into(),
            clean_url.to_string(),
        ]);

        let output = tokio::process::Command::new(&status.path)
            .args(&args)
            .output()
            .await;
        if let Some(ck) = tmp_cookie_file {
            let _ = fs::remove_file(ck);
        }
        let output = output.map_err(|e| format!("run yt-dlp: {e}"))?;
        if !output.status.success() {
            return Err(String::from_utf8_lossy(&output.stderr).trim().to_string());
        }

        let stdout = String::from_utf8_lossy(&output.stdout);
        let mut files = Vec::new();
        let mut extractor = String::new();
        let mut title = String::new();
        for line in stdout.lines() {
            if let Some(fp) = line.strip_prefix("ANYPROFILE_FILE:") {
                let fp = fp.trim();
                if !fp.is_empty() {
                    files.push(fp.to_string());
                }
            } else if let Some(meta) = line.strip_prefix("ANYPROFILE_META:")
                && let Some((ext, t)) = meta.split_once('\t')
            {
                if extractor.is_empty() {
                    extractor = ext.trim().to_string();
                }
                if title.is_empty() {
                    title = t.trim().to_string();
                }
            }
        }

        Ok(MediaDownloadResult {
            files,
            out_dir: out_dir_path.to_string_lossy().into_owned(),
            title,
            extractor,
            used_profile,
            used_cookies,
            used_proxy,
        })
    }

    pub async fn install_mobile_runtime<F>(&self, on_progress: F) -> Result<(), String>
    where
        F: Fn(&str, u64, u64) + Send + Sync,
    {
        self.require_pro()?;
        let install_id = self.install_id();
        let platform = pro::host_platform();
        let runtimes =
            pro::fetch_signed_runtimes(&self.secrets, &install_id, &self.version).await?;
        let pkg = runtimes
            .into_iter()
            .find(|r| r.engine == "anymobile-avo" && r.platform == platform && !r.url.is_empty())
            .map(|r| mobile_engine::avo::RuntimePackage {
                version: r.version,
                url: r.url,
                sha256: r.sha256,
            });
        self.avo.install_runtime_and_image(pkg, on_progress).await?;
        self.notify("mobile");
        Ok(())
    }

    pub fn fury_personas(&self) -> Vec<Persona> {
        let bin_name = if cfg!(windows) {
            "fury-config.exe"
        } else {
            "fury-config"
        };
        let mut candidates = Vec::new();
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            candidates.push(dir.join(bin_name));
            candidates.push(dir.join("../Resources").join(bin_name));
            candidates.push(dir.join("resources").join(bin_name));
        }
        candidates.push(PathBuf::from("tools/fury-config/target/release").join(bin_name));
        candidates.push(PathBuf::from("build").join(bin_name));
        let Some(bin) = candidates.into_iter().find(|p| p.exists()) else {
            return Vec::new();
        };
        let os_arg = if cfg!(target_os = "macos") {
            "macos"
        } else if cfg!(windows) {
            "windows"
        } else {
            "linux"
        };
        let mut cmd = std::process::Command::new(&bin);
        cmd.args(["personas", "--os", os_arg]);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let Ok(out) = cmd.output() else {
            return Vec::new();
        };
        if !out.status.success() {
            return Vec::new();
        }
        let Ok(arr) = serde_json::from_slice::<Vec<Value>>(&out.stdout) else {
            return Vec::new();
        };
        arr.into_iter()
            .filter_map(|v| {
                let id = v.get("id")?.as_str()?.to_string();
                let screen = v
                    .get("screen")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let gpu = v
                    .get("gpu")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let weight = v
                    .get("weight")
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                Some(Persona {
                    id,
                    screen,
                    gpu,
                    weight,
                })
            })
            .collect()
    }
}
