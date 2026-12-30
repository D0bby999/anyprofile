// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use browser_agent::automation::FlowStore;
use browser_agent::hub::Hub;
use browser_engine::engine::{AnyBrowserEngine, BrowserEngine};
use browser_engine::launcher::{self, Launcher};
use browser_engine::{bookmarks, cookies, extension, netproxy, site, snapshot};
use futures_util::stream::{self, StreamExt};
use mobile_engine::apk;
use mobile_engine::avo::{AvoDriver, StartOptions};
use mobile_engine::drivers::{PhysicalDriver, SyncCoordinator};
use mobile_engine::realtime::RealtimeHub;
use mobile_engine::types::{Device, ViewBadge};
use native_bridge::{disk, sys};
use storage_core::error::StorageError;
use storage_core::secrets::{
    SERVICE_ACCOUNT_PASSWORD, SERVICE_API_TOKEN, SERVICE_COOKIE_KEY, SERVICE_PROXY,
    SERVICE_SNAPSHOT_KEY, SERVICE_TOTP, SecretStore,
};
use storage_core::store::{
    Account, CustomSite, Extension, Folder, MobileAPK, MobileDevice, Profile, ProfileFilter, Proxy,
    SETTING_AGENT_MUTE_AUDIO, SETTING_MAX_CONCURRENT_LAUNCHES, SETTING_ON_OPEN,
    SETTING_PROFILE_ORDER, Snapshot, Template,
};
use storage_core::{Dirs, Store, totp};
use zeroize::Zeroize;

use crate::dto::*;

pub use mobile_engine::types::APK_HOST_NOTES;
pub const DEFAULT_MOBILE_SCREEN_W: i32 = 780;
pub const DEFAULT_MOBILE_SCREEN_H: i32 = 1688;
pub const DEFAULT_MOBILE_DENSITY: i32 = 320;
pub const APK_ACCOUNT_SCREEN_W: i32 = DEFAULT_MOBILE_SCREEN_W;
pub const APK_ACCOUNT_SCREEN_H: i32 = DEFAULT_MOBILE_SCREEN_H;
pub const APK_ACCOUNT_DENSITY: i32 = DEFAULT_MOBILE_DENSITY;
pub const APK_ACCOUNT_RAM_MB: i32 = 3072;
pub const APK_ACCOUNT_CPUS: i32 = 2;

pub(crate) fn normalize_legacy_apk_screen(dev: &mut MobileDevice) -> bool {
    let is_apk = dev.notes == APK_HOST_NOTES || !dev.apk_package.is_empty();
    if !is_apk {
        return false;
    }
    let is_legacy = dev.screen_w <= 0
        || dev.screen_h <= 0
        || matches!(
            (dev.screen_w, dev.screen_h),
            (480, 854) | (540, 1170) | (720, 1280) | (720, 1600)
        );
    if !is_legacy {
        return false;
    }
    dev.screen_w = DEFAULT_MOBILE_SCREEN_W;
    dev.screen_h = DEFAULT_MOBILE_SCREEN_H;
    dev.density = DEFAULT_MOBILE_DENSITY;
    true
}

pub type DataChangedCb = Arc<dyn Fn(&str) + Send + Sync>;

pub struct RecordingMacroState {
    pub id: String,
    pub name: String,
    pub device_id: String,
    pub last_event_at: Instant,
    pub pending_down: Option<(Instant, f64, f64)>,
    pub steps: Vec<MacroStep>,
}

pub struct CoreService {
    pub store: Arc<Store>,
    pub secrets: Arc<dyn SecretStore>,
    pub dirs: Dirs,
    pub engines: Vec<Arc<dyn BrowserEngine>>,
    pub launcher: Arc<Launcher>,
    pub agent_hub: Arc<Hub>,
    pub avo: Arc<AvoDriver>,
    pub physical: Arc<PhysicalDriver>,
    pub realtime: Arc<RealtimeHub>,
    pub sync: Arc<SyncCoordinator>,
    pub flows: FlowStore,
    pub version: String,
    pub recording_macro: Mutex<Option<RecordingMacroState>>,
    pub macro_cancel: Arc<AtomicBool>,
    on_change: DataChangedCb,
    perf_mode: Mutex<String>,
    hotkeys_enabled: Mutex<bool>,
    mobile_launch_locks: Mutex<HashMap<String, Arc<tokio::sync::Mutex<()>>>>,
    pub(crate) apk_host_active_pkg: Mutex<String>,
}

impl CoreService {
    pub fn new(
        store: Arc<Store>,
        secrets: Arc<dyn SecretStore>,
        dirs: Dirs,
        version: impl Into<String>,
        on_change: Option<DataChangedCb>,
        on_launch: Option<launcher::ChangeCallback>,
    ) -> Arc<Self> {
        let anybrowser: Arc<dyn BrowserEngine> = Arc::new(AnyBrowserEngine::new(dirs.clone()));
        let engines = vec![anybrowser];
        let launcher = Arc::new(Launcher::new(
            Arc::clone(&store),
            Arc::clone(&secrets),
            dirs.clone(),
            engines.clone(),
            on_launch,
        ));
        let avo = AvoDriver::new(dirs.clone());
        let adb_bin = avo
            .runtime()
            .map(|r| r.adb_bin)
            .unwrap_or_else(|| "adb".into());
        let physical = Arc::new(PhysicalDriver::new(adb_bin));

        // Restore saved mobile focus audio & perf mode settings on startup.
        if store.get_setting("mobile_focus_audio").unwrap_or_default() == "1" {
            avo.set_focus_audio(true);
        }
        let saved_perf = store
            .get_setting("mobile_perf_mode")
            .unwrap_or_else(|_| "normal".into());
        if !saved_perf.is_empty() {
            avo.set_perf_mode(&saved_perf);
        }

        let on_change: DataChangedCb = on_change.unwrap_or_else(|| Arc::new(|_| {}));
        let on_agent = Arc::clone(&on_change);
        let svc = Arc::new(Self {
            flows: FlowStore::new(dirs.root.join("flows")),
            store,
            secrets,
            dirs,
            engines,
            launcher,
            agent_hub: Arc::new(Hub::with_on_change(
                Duration::from_secs(30),
                Arc::new(move || (on_agent)("agent")),
            )),
            avo,
            physical,
            realtime: Arc::new(RealtimeHub::new()),
            sync: Arc::new(SyncCoordinator::default()),
            version: version.into(),
            recording_macro: Mutex::new(None),
            macro_cancel: Arc::new(AtomicBool::new(false)),
            on_change,
            perf_mode: Mutex::new(if saved_perf.is_empty() {
                "normal".into()
            } else {
                saved_perf
            }),
            hotkeys_enabled: Mutex::new(true),
            mobile_launch_locks: Mutex::default(),
            apk_host_active_pkg: Mutex::new(String::new()),
        });

        // Wire AVO live callbacks (view state changes, master sync mirroring, and VMM exit notification).
        let svc_view = Arc::downgrade(&svc);
        svc.avo.set_on_view_state(Arc::new(move |_dev_id, _ev, _landscape| {
            if let Some(s) = svc_view.upgrade() {
                s.notify("mobile");
            }
        }));
        let svc_input = Arc::downgrade(&svc);
        svc.avo.set_on_master_input(Arc::new(move |dev_id, ev| {
            if let Some(s) = svc_input.upgrade() {
                s.record_macro_input(dev_id, &ev);
                s.mirror_master_input(dev_id, ev);
            }
        }));
        let svc_exit = Arc::downgrade(&svc);
        svc.avo.set_on_exit(Arc::new(move |dev_id| {
            if let Some(s) = svc_exit.upgrade() {
                let _ = s.store.delete_mobile_launch(dev_id);
                s.notify("mobile");
            }
        }));
        svc
    }

    pub fn notify(&self, kind: &str) {
        (self.on_change)(kind);
    }

    pub fn random_id() -> String {
        let mut b = [0u8; 8];
        let _ = getrandom::getrandom(&mut b);
        hex::encode(b)
    }

    pub fn random_u64() -> u64 {
        let mut b = [0u8; 8];
        let _ = getrandom::getrandom(&mut b);
        u64::from_le_bytes(b)
    }

    pub fn proxy_expiry_state(expires_on: &str) -> String {
        let trimmed = expires_on.trim();
        if trimmed.is_empty() {
            return String::new();
        }
        let Ok(d) = chrono::NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") else {
            return String::new();
        };
        let today = chrono::Utc::now().date_naive();
        let days = (d - today).num_days();
        if days < 0 {
            "expired".into()
        } else if days <= 7 {
            "soon".into()
        } else {
            String::new()
        }
    }

    pub fn country_locale(country: &str) -> (&'static str, &'static str) {
        match country.to_ascii_uppercase().as_str() {
            "VN" => ("vi-VN,vi,en-US,en", "vi-VN"),
            "JP" => ("ja-JP,ja,en-US,en", "ja-JP"),
            "KR" => ("ko-KR,ko,en-US,en", "ko-KR"),
            "DE" => ("de-DE,de,en-US,en", "de-DE"),
            "FR" => ("fr-FR,fr,en-US,en", "fr-FR"),
            "GB" | "UK" => ("en-GB,en", "en-GB"),
            "AU" => ("en-AU,en", "en-AU"),
            "CA" => ("en-CA,en", "en-CA"),
            "ES" => ("es-ES,es,en-US,en", "es-ES"),
            "IT" => ("it-IT,it,en-US,en", "it-IT"),
            "BR" => ("pt-BR,pt,en-US,en", "pt-BR"),
            "SG" => ("en-SG,en", "en-SG"),
            "TW" => ("zh-TW,zh,en-US,en", "zh-TW"),
            "HK" => ("zh-HK,zh,en-US,en", "zh-HK"),
            "TH" => ("th-TH,th,en-US,en", "th-TH"),
            "ID" => ("id-ID,id,en-US,en", "id-ID"),
            _ => ("en-US,en", "en-US"),
        }
    }

    pub fn apply_proxy_network(p: &mut Profile, px: &Proxy) {
        if !px.timezone.is_empty() {
            p.timezone = px.timezone.clone();
        }
        if !px.country.is_empty() {
            let (langs, ui) = Self::country_locale(&px.country);
            p.languages = langs.into();
            p.ui_locale = ui.into();
        }
        if px.lat.is_some() && px.lon.is_some() {
            p.lat = px.lat;
            p.lon = px.lon;
        }
    }

    pub fn normalize_start_urls(raw: &str) -> Result<String, String> {
        let mut out = Vec::new();
        for line in raw.lines() {
            let s = line.trim();
            if s.is_empty() {
                continue;
            }
            let u = url::Url::parse(s).map_err(|_| format!("invalid start URL: {s}"))?;
            if u.scheme() != "http" && u.scheme() != "https" {
                return Err(format!("start URL must use http or https: {s}"));
            }
            out.push(s.to_string());
            if out.len() > 10 {
                return Err("at most 10 start URLs are allowed".into());
            }
        }
        Ok(out.join("\n"))
    }

    pub fn next_free_proxy(&self) -> Option<String> {
        let rows = self.list_proxies().ok()?;
        rows.into_iter()
            .find(|r| r.assignable && r.used_by.is_empty())
            .map(|r| r.proxy.id)
    }

    pub fn free_proxy_ids(&self) -> Vec<String> {
        self.list_proxies()
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r.assignable && r.used_by.is_empty())
            .map(|r| r.proxy.id)
            .collect()
    }

    // --- Profiles ---

    pub fn list_profiles(&self, filter: &ProfileFilter) -> Result<Vec<ProfileRow>, String> {
        let profiles = self
            .store
            .list_profiles(filter)
            .map_err(|e| e.to_string())?;
        let proxies: HashMap<String, Proxy> = self
            .store
            .list_proxies()
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|p| (p.id.clone(), p))
            .collect();
        let running: HashMap<String, launcher::Info> = self
            .launcher
            .running_infos()
            .into_iter()
            .map(|i| (i.profile_id.clone(), i))
            .collect();
        let ids: Vec<String> = profiles.iter().map(|p| p.id.clone()).collect();
        let exits = self.store.latest_exits(&ids).map_err(|e| e.to_string())?;
        let checks_map = self.store.latest_checks(&ids).map_err(|e| e.to_string())?;
        let order_map: HashMap<String, usize> = self
            .store
            .get_setting(SETTING_PROFILE_ORDER)
            .ok()
            .and_then(|s| serde_json::from_str::<Vec<String>>(&s).ok())
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .map(|(i, id)| (id, i + 1))
            .collect();

        let mut rows = Vec::with_capacity(profiles.len());
        for p in profiles {
            let run = running.get(&p.id);
            let px = proxies.get(&p.proxy_id);
            let pair = exits.get(&p.id);
            let last_exit_ip = pair.map(|x| x[0].exit_ip.clone()).unwrap_or_default();
            let prev_exit_ip = pair.map(|x| x[1].exit_ip.clone()).unwrap_or_default();
            let last_exit_country = pair.map(|x| x[0].exit_country.clone()).unwrap_or_default();
            let last_exit_at = pair.map(|x| x[0].started_at.clone()).unwrap_or_default();
            let ip_changed = !last_exit_ip.is_empty()
                && !prev_exit_ip.is_empty()
                && last_exit_ip != prev_exit_ip;
            let last_exit = if !last_exit_ip.is_empty() || !last_exit_country.is_empty() {
                Some(ExitSummary {
                    ip: last_exit_ip.clone(),
                    country: last_exit_country,
                    at: last_exit_at,
                })
            } else {
                None
            };
            let proxy_expiry = px
                .map(|x| Self::proxy_expiry_state(&x.expires_on))
                .unwrap_or_default();
            let mut flags = Vec::new();
            if let Some(x) = px {
                if !x.failed_at.is_empty() {
                    flags.push(Flag {
                        id: "proxy_failed".into(),
                        level: "danger".into(),
                        params: HashMap::new(),
                    });
                }
                if proxy_expiry == "expired" {
                    flags.push(Flag {
                        id: "proxy_expired".into(),
                        level: "danger".into(),
                        params: HashMap::new(),
                    });
                } else if proxy_expiry == "soon" {
                    flags.push(Flag {
                        id: "proxy_expiring".into(),
                        level: "warn".into(),
                        params: HashMap::new(),
                    });
                }
            }
            if ip_changed {
                let mut params = HashMap::new();
                params.insert("prev".into(), prev_exit_ip);
                params.insert("now".into(), last_exit_ip);
                flags.push(Flag {
                    id: "ip_changed".into(),
                    level: "warn".into(),
                    params,
                });
            }
            let checks = checks_map
                .get(&p.id)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            let position = order_map.get(&p.id).copied().unwrap_or(0);
            rows.push(ProfileRow {
                state: run
                    .map(|r| format!("{:?}", r.state).to_ascii_lowercase())
                    .unwrap_or_else(|| "stopped".into()),
                mode: run
                    .and_then(|r| r.mode)
                    .map(|m| format!("{:?}", m).to_ascii_lowercase())
                    .unwrap_or_default(),
                state_error: run.map(|r| r.error.clone()).unwrap_or_default(),
                cdp_port: run.map(|r| r.cdp_port).unwrap_or(0),
                proxy_label: px.map(|x| x.label.clone()).unwrap_or_default(),
                proxy_country: px.map(|x| x.country.clone()).unwrap_or_default(),
                proxy_exit_ip: px.map(|x| x.exit_ip.clone()).unwrap_or_default(),
                proxy_expiry,
                last_exit,
                flags,
                checks,
                position,
                profile: p,
            });
        }
        Ok(rows)
    }

    pub fn list_profiles_page(
        &self,
        mut filter: ProfileFilter,
        limit: i32,
        offset: i32,
    ) -> Result<ProfilePage, String> {
        let total = self
            .store
            .count_profiles(&filter)
            .map_err(|e| e.to_string())?;
        filter.limit = limit;
        filter.offset = offset;
        let rows = self.list_profiles(&filter)?;
        Ok(ProfilePage { rows, total })
    }

    pub fn create_profile(&self, input: &NewProfile) -> Result<Profile, String> {
        let eng_id = if input.engine.is_empty() {
            let def = self.store.get_setting("default_engine").unwrap_or_default();
            if def.is_empty() {
                "anybrowser".to_string()
            } else {
                def
            }
        } else {
            input.engine.clone()
        };
        let eng = self
            .engines
            .iter()
            .find(|e| e.id() == eng_id)
            .ok_or_else(|| format!("unknown browser engine: {eng_id}"))?;
        let ident = eng.new_identity(Self::random_u64())?;
        let eng_status = eng.status("");
        let eng_ver = if !eng_status.version.version.is_empty() {
            eng_status.version.version
        } else {
            eng.releases()
                .into_iter()
                .next()
                .map(|r| r.version)
                .unwrap_or_default()
        };
        let start_url = Self::normalize_start_urls(&input.start_url)?;

        let resolved_proxy_id = match input.proxy_id.trim() {
            "auto" => self
                .next_free_proxy()
                .ok_or_else(|| "no free proxy available".to_string())?,
            "none" | "" => String::new(),
            other => other.to_string(),
        };

        let mut p = Profile {
            id: Self::random_id(),
            name: if input.name.trim().is_empty() {
                format!("Profile {}", self.store.profile_count().unwrap_or(0) + 1)
            } else {
                input.name.trim().to_string()
            },
            engine: eng.id().to_string(),
            engine_version: eng_ver,
            engine_meta: ident.meta,
            persona_id: if input.persona_id.is_empty() {
                ident.persona_id
            } else {
                input.persona_id.clone()
            },
            seed_hex: ident.seed_hex,
            platform: ident.platform,
            proxy_id: resolved_proxy_id.clone(),
            timezone: if input.timezone.is_empty() {
                "UTC".into()
            } else {
                input.timezone.clone()
            },
            languages: if input.languages.is_empty() {
                "en-US,en".into()
            } else {
                input.languages.clone()
            },
            ui_locale: if input.ui_locale.is_empty() {
                "en-US".into()
            } else {
                input.ui_locale.clone()
            },
            sites: input.sites.clone(),
            start_url,
            notes: input.notes.clone(),
            tags: input.tags.clone(),
            folder_id: input.folder_id.clone(),
            ..Default::default()
        };
        if !resolved_proxy_id.is_empty()
            && input.timezone.is_empty()
            && let Ok(px) = self.store.get_proxy(&resolved_proxy_id)
        {
            Self::apply_proxy_network(&mut p, &px);
        }
        self.store
            .create_profile(&mut p)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(p)
    }

    pub fn create_profiles(&self, input: &BulkCreate) -> Result<Vec<Profile>, String> {
        let count = input.count;
        if count == 0 || count > 100 {
            return Err("count must be between 1 and 100".into());
        }
        let base = input.base_name.trim();
        if base.is_empty() {
            return Err("base name is required".into());
        }
        let free_proxies = if input.proxy.trim() == "auto" {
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
        let mut free_iter = free_proxies.into_iter();
        let mut created = Vec::with_capacity(count);
        for i in 0..count {
            let proxy_id = match input.proxy.trim() {
                "auto" => free_iter.next().unwrap_or_default(),
                "none" | "" => String::new(),
                other => other.to_string(),
            };
            let name = if count == 1 {
                base.to_string()
            } else {
                format!("{base} {}", i + 1)
            };
            let p = self.create_profile(&NewProfile {
                name,
                engine: input.engine.clone(),
                proxy_id,
                sites: input.sites.clone(),
                start_url: input.start_url.clone(),
                notes: input.notes.clone(),
                tags: input.tags.clone(),
                ..Default::default()
            })?;
            created.push(p);
        }
        Ok(created)
    }

    pub fn update_profile(&self, p: &Profile) -> Result<(), String> {
        let mut updated = p.clone();
        updated.start_url = Self::normalize_start_urls(&updated.start_url)?;
        if let Ok(cur) = self.store.get_profile(&updated.id)
            && cur.proxy_id != updated.proxy_id
            && !updated.proxy_id.is_empty()
            && let Ok(px) = self.store.get_proxy(&updated.proxy_id)
        {
            Self::apply_proxy_network(&mut updated, &px);
        }
        self.store
            .update_profile(&updated)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn trash_profile(&self, id: &str) -> Result<(), String> {
        if self.launcher.is_running_or_starting(id) {
            return Err("stop the running profile before moving it to Trash".into());
        }
        self.store
            .soft_delete_profile(id)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn restore_profile(&self, id: &str) -> Result<(), String> {
        self.store
            .restore_profile(id)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn purge_profile(&self, id: &str) -> Result<(), String> {
        if self.launcher.is_running_or_starting(id) {
            return Err("stop the running profile before purging it".into());
        }
        let prof = self.store.get_profile(id).map_err(|e| e.to_string())?;
        if prof.deleted_at.is_empty() {
            return Err("profile_not_trashed: move the profile to Trash before purging".into());
        }
        for acc in &prof.accounts {
            if !acc.secret_key.is_empty() {
                let _ = self.secrets.delete(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key);
                let _ = self.secrets.delete(SERVICE_TOTP, &acc.secret_key);
            }
        }
        let _ = self.secrets.delete(SERVICE_COOKIE_KEY, id);
        let dir = self.dirs.profile(id);
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| format!("remove profile dir: {e}"))?;
        }
        let snap_dir = self.dirs.profile_snapshots(id);
        if snap_dir.exists() {
            let _ = fs::remove_dir_all(&snap_dir);
        }
        let log_file = self.dirs.logs().join(format!("browser-{id}.log"));
        let _ = fs::remove_file(log_file);
        self.store.purge_profile(id).map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn resolve_profile_id(&self, query: &str) -> Result<String, String> {
        let q = query.trim();
        if self.store.get_profile(q).is_ok() {
            return Ok(q.to_string());
        }
        let all = self
            .store
            .list_profiles(&ProfileFilter::default())
            .map_err(|e| e.to_string())?;
        if let Some(rest) = q.strip_prefix('#')
            && let Ok(serial) = rest.parse::<i32>()
            && let Some(p) = all.iter().find(|p| p.serial == serial)
        {
            return Ok(p.id.clone());
        }
        if let Some(p) = all.iter().find(|p| p.name.eq_ignore_ascii_case(q)) {
            return Ok(p.id.clone());
        }
        Err(format!("profile not found: {query}"))
    }

    // --- Proxies ---

    pub fn proxy_to_row(&self, p: Proxy, usage: &HashMap<String, Vec<String>>) -> ProxyRow {
        let used_by = usage.get(&p.id).cloned().unwrap_or_default();
        let expiry = Self::proxy_expiry_state(&p.expires_on);
        let assignable = p.failed_at.is_empty() && expiry != "expired";
        ProxyRow {
            proxy: p,
            used_by,
            expiry,
            assignable,
        }
    }

    pub fn list_proxies(&self) -> Result<Vec<ProxyRow>, String> {
        let proxies = self.store.list_proxies().map_err(|e| e.to_string())?;
        let usage = self.store.proxy_usage().unwrap_or_default();
        Ok(proxies
            .into_iter()
            .map(|p| self.proxy_to_row(p, &usage))
            .collect())
    }

    pub async fn add_proxy(&self, input: &ProxyInput) -> Result<AddProxyResult, String> {
        let scheme = netproxy::normalize_scheme(&input.scheme)
            .ok_or_else(|| format!("unsupported scheme {:?}", input.scheme))?;
        let host = input.host.trim().to_string();
        if host.is_empty() || input.port <= 0 || input.port > 65535 {
            return Err("proxy host and port (1..65535) are required".into());
        }
        let expires_on = input.expires_on.trim().to_string();
        if !expires_on.is_empty()
            && chrono::NaiveDate::parse_from_str(&expires_on, "%Y-%m-%d").is_err()
        {
            return Err(format!("invalid expiresOn date: {expires_on}"));
        }
        let mut p = Proxy {
            id: Self::random_id(),
            label: if input.label.trim().is_empty() {
                format!("{}:{}", host, input.port)
            } else {
                input.label.trim().to_string()
            },
            scheme: scheme.to_string(),
            host,
            port: input.port,
            username: input.username.clone(),
            note: input.note.clone(),
            expires_on,
            ..Default::default()
        };
        self.store
            .create_proxy(&mut p)
            .map_err(|e| e.to_string())?;
        if !input.password.is_empty()
            && let Err(e) = self
                .secrets
                .set(SERVICE_PROXY, &p.id, input.password.as_bytes())
        {
            let _ = self.store.delete_proxy(&p.id);
            return Err(format!("save proxy password: {e}"));
        }
        self.notify("proxies");
        let (proxy, check_err) = match self.check_proxy(&p.id).await {
            Ok(checked) => (checked, String::new()),
            Err(err) => (
                self.store.get_proxy(&p.id).unwrap_or(p),
                err,
            ),
        };
        let usage = self.store.proxy_usage().unwrap_or_default();
        Ok(AddProxyResult {
            proxy: self.proxy_to_row(proxy, &usage),
            check_err,
        })
    }

    pub async fn check_proxy(&self, id: &str) -> Result<Proxy, String> {
        let mut px = self.store.get_proxy(id).map_err(|e| e.to_string())?;
        let pass = match self.secrets.get(SERVICE_PROXY, id) {
            Ok(b) => String::from_utf8(b).map_err(|e| format!("invalid proxy password utf8: {e}"))?,
            Err(StorageError::SecretNotFound) => String::new(),
            Err(e) => return Err(format!("read proxy password: {e}")),
        };
        let up = netproxy::Upstream {
            scheme: px.scheme.clone(),
            host: px.host.clone(),
            port: px.port as u16,
            username: px.username.clone(),
            password: pass,
        };
        match netproxy::check(&up).await {
            Ok(exit) => {
                px.exit_ip = exit.ip;
                px.country = exit.country;
                px.timezone = exit.timezone;
                px.lat = exit.lat;
                px.lon = exit.lon;
                px.rotating = exit.rotating;
                px.exit_ip6 = exit.ipv6;
                px.timezone6 = exit.ipv6_timezone;
                self.store
                    .save_proxy_check(&px)
                    .map_err(|e| e.to_string())?;
                self.notify("proxies");
                self.store.get_proxy(id).map_err(|e| e.to_string())
            }
            Err(e) => {
                let _ = self.store.save_proxy_failure(id);
                self.notify("proxies");
                Err(e)
            }
        }
    }

    pub async fn import_proxies(
        &self,
        text: &str,
        expires_on: &str,
    ) -> Result<ImportResult, String> {
        let exp = expires_on.trim();
        if !exp.is_empty() && chrono::NaiveDate::parse_from_str(exp, "%Y-%m-%d").is_err() {
            return Err(format!("invalid expiresOn date: {exp}"));
        }
        let parsed = netproxy::parse_list(text);
        let mut res = ImportResult::default();
        let mut created: Vec<(String, String)> = Vec::new();
        for item in parsed {
            if !item.err.is_empty() {
                res.failed.push(item);
                continue;
            }
            let up = item.upstream;
            let mut p = Proxy {
                id: Self::random_id(),
                label: format!("{}:{}", up.host, up.port),
                scheme: up.scheme,
                host: up.host,
                port: up.port as i32,
                username: up.username,
                note: item.note,
                expires_on: exp.to_string(),
                ..Default::default()
            };
            if self.store.create_proxy(&mut p).is_ok() {
                if !up.password.is_empty()
                    && let Err(e) = self
                        .secrets
                        .set(SERVICE_PROXY, &p.id, up.password.as_bytes())
                {
                    let _ = self.store.delete_proxy(&p.id);
                    return Err(format!("save proxy password: {e}"));
                }
                res.added += 1;
                created.push((p.id, p.label));
            }
        }
        self.notify("proxies");

        // Check imported proxies concurrently (bounded to 8 in-flight probes).
        let results: Vec<(String, Result<Proxy, String>)> = stream::iter(created)
            .map(|(id, label)| async move { (label, self.check_proxy(&id).await) })
            .buffer_unordered(8)
            .collect()
            .await;
        for (label, r) in results {
            if let Err(err) = r {
                res.unreachable.push(label.clone());
                let low = err.to_ascii_lowercase();
                if low.contains("407") || low.contains("auth") || low.contains("rejected") {
                    res.rejected.push(label);
                }
            }
        }
        Ok(res)
    }

    pub fn update_proxy(&self, id: &str, meta: &ProxyMeta) -> Result<(), String> {
        let mut cur = self.store.get_proxy(id).map_err(|e| e.to_string())?;
        cur.label = meta.label.clone();
        cur.note = meta.note.clone();
        let exp = meta.expires_on.trim();
        if !exp.is_empty() && chrono::NaiveDate::parse_from_str(exp, "%Y-%m-%d").is_err() {
            return Err(format!("invalid expiresOn date: {exp}"));
        }
        cur.expires_on = exp.to_string();
        let mut conn_changed = false;
        if let Some(ref s) = meta.scheme
            && !s.is_empty()
        {
            cur.scheme = netproxy::normalize_scheme(s)
                .ok_or_else(|| format!("unsupported scheme {s:?}"))?
                .to_string();
            conn_changed = true;
        }
        if let Some(ref h) = meta.host
            && !h.trim().is_empty()
        {
            cur.host = h.trim().to_string();
            conn_changed = true;
        }
        if let Some(port) = meta.port
            && port > 0
            && port <= 65535
        {
            cur.port = port;
            conn_changed = true;
        }
        if let Some(ref u) = meta.username {
            cur.username = u.clone();
            conn_changed = true;
        }
        if conn_changed {
            self.store
                .update_proxy_connection(&cur, true)
                .map_err(|e| e.to_string())?;
        } else {
            self.store
                .update_proxy_meta(id, &cur.label, &cur.note, &cur.expires_on)
                .map_err(|e| e.to_string())?;
        }
        // Only overwrite the stored password when a non-empty replacement was supplied.
        if let Some(ref pw) = meta.password
            && !pw.is_empty()
        {
            self.secrets
                .set(SERVICE_PROXY, id, pw.as_bytes())
                .map_err(|e| e.to_string())?;
        }
        self.notify("proxies");
        Ok(())
    }

    pub fn delete_proxy(&self, id: &str) -> Result<(), String> {
        // Refuse deleting a proxy currently bound to a running browser profile or mobile VM.
        for info in self.launcher.running_infos() {
            if let Ok(p) = self.store.get_profile(&info.profile_id)
                && p.proxy_id == id
            {
                return Err("proxy_in_use: stop running profiles using this proxy first".into());
            }
        }
        for run in self.avo.running_devices() {
            if let Ok(d) = self.store.get_mobile_device(&run.device_id)
                && d.proxy_id == id
            {
                return Err("proxy_in_use: stop running mobile devices using this proxy first".into());
            }
        }
        self.store.delete_proxy(id).map_err(|e| e.to_string())?;
        let _ = self.secrets.delete(SERVICE_PROXY, id);
        self.notify("proxies");
        self.notify("profiles");
        self.notify("mobile");
        Ok(())
    }

    // --- Folders, Sites, Templates, Extensions, Accounts, Snapshots ---

    pub fn list_folders(&self) -> Result<(Vec<FolderRow>, i32), String> {
        let folders = self.store.list_folders().map_err(|e| e.to_string())?;
        let counts = self.store.folder_counts().unwrap_or_default();
        let unfiled = *counts.get("").unwrap_or(&0);
        let rows = folders
            .into_iter()
            .map(|f| {
                let count = *counts.get(&f.id).unwrap_or(&0);
                FolderRow { folder: f, count }
            })
            .collect();
        Ok((rows, unfiled))
    }

    pub fn create_folder(&self, name: &str, color: &str) -> Result<Folder, String> {
        let mut f = Folder {
            id: Self::random_id(),
            name: name.to_string(),
            color: color.to_string(),
            ..Default::default()
        };
        self.store
            .create_folder(&mut f)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(f)
    }

    pub fn sites(&self) -> Result<Vec<site::Site>, String> {
        let mut out = site::builtin();
        for c in self.store.list_custom_sites().map_err(|e| e.to_string())? {
            out.push(site::Site {
                id: c.id,
                name: c.name,
                group: "Custom".into(),
                domains: c.domains,
                start_url: c.start_url,
                start_urls: HashMap::new(),
                icon: String::new(),
                color: c.color,
                custom: true,
            });
        }
        Ok(out)
    }

    pub fn create_site(&self, input: &SiteInput) -> Result<site::Site, String> {
        let mut c = CustomSite {
            id: format!("custom-{}", Self::random_id()),
            name: input.name.trim().to_string(),
            domains: input.domains.clone(),
            start_url: input.start_url.clone(),
            color: input.color.clone(),
            created_at: String::new(),
        };
        self.store
            .create_custom_site(&mut c)
            .map_err(|e| e.to_string())?;
        self.notify("sites");
        Ok(site::Site {
            id: c.id,
            name: c.name,
            group: "Custom".into(),
            domains: c.domains,
            start_url: c.start_url,
            start_urls: HashMap::new(),
            icon: String::new(),
            color: c.color,
            custom: true,
        })
    }

    pub fn add_extension(&self, src_path: &Path) -> Result<Extension, String> {
        let id = Self::random_id();
        let dst = self.dirs.extension(&id);
        let manifest = extension::unpack(src_path, &dst)?;
        let mut ext = Extension {
            id,
            name: manifest.name,
            version: manifest.version,
            ..Default::default()
        };
        if let Err(e) = self.store.create_extension(&mut ext) {
            let _ = fs::remove_dir_all(&dst);
            return Err(e.to_string());
        }
        self.notify("extensions");
        Ok(ext)
    }

    pub fn set_account_password(
        &self,
        profile_id: &str,
        site_id: &str,
        password: &str,
    ) -> Result<(), String> {
        let mut acc = self
            .store
            .account(profile_id, site_id)
            .map_err(|e| e.to_string())?;
        self.secrets
            .set(SERVICE_ACCOUNT_PASSWORD, &acc.secret_key, password.as_bytes())
            .map_err(|e| e.to_string())?;
        acc.has_password = true;
        self.store
            .save_account(profile_id, &acc)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn set_totp(&self, profile_id: &str, site_id: &str, secret: &str) -> Result<(), String> {
        let key = totp::parse_secret(secret).map_err(|e| e.to_string())?;
        let mut acc = self
            .store
            .account(profile_id, site_id)
            .map_err(|e| e.to_string())?;
        self.secrets
            .set(SERVICE_TOTP, &acc.secret_key, &key)
            .map_err(|e| e.to_string())?;
        acc.has_totp = true;
        self.store
            .save_account(profile_id, &acc)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn totp_code(&self, profile_id: &str, site_id: &str) -> Result<TotpCode, String> {
        let acc = self
            .store
            .account(profile_id, site_id)
            .map_err(|e| e.to_string())?;
        let mut key = self
            .secrets
            .get(SERVICE_TOTP, &acc.secret_key)
            .map_err(|e| e.to_string())?;
        let (code, seconds_left) = totp::code(&key, chrono::Utc::now().timestamp());
        key.zeroize();
        Ok(TotpCode { code, seconds_left })
    }

    pub fn take_snapshot(&self, profile_id: &str, reason: &str) -> Result<Snapshot, String> {
        if self.launcher.is_running_or_starting(profile_id) {
            return Err("snapshot_profile_running: close the profile before taking a snapshot".into());
        }
        let mut key = self.snapshot_key()?;
        let src = self.dirs.profile(profile_id);
        if !src.exists() {
            key.zeroize();
            return Err("profile has no browser data yet".into());
        }
        let snap_dir = self.dirs.profile_snapshots(profile_id);
        fs::create_dir_all(&snap_dir).map_err(|e| e.to_string())?;
        let fname = format!(
            "{}-{}.apsnap",
            chrono::Utc::now().format("%Y%m%d-%H%M%S"),
            Self::random_id()
        );
        let dst = snap_dir.join(&fname);
        let f = fs::File::create(&dst).map_err(|e| e.to_string())?;
        let write_res = snapshot::write_dir(f, &src, &key, &|rel, _| {
            rel.contains("/Cache/") || rel.contains("/Code Cache/")
        });
        key.zeroize();
        let bytes = match write_res {
            Ok(b) => b as i64,
            Err(e) => {
                let _ = fs::remove_file(&dst);
                return Err(e);
            }
        };
        let mut snap = Snapshot {
            id: 0,
            profile_id: profile_id.to_string(),
            created_at: String::new(),
            reason: reason.to_string(),
            bytes,
            file: fname,
        };
        if let Err(e) = self.store.add_snapshot(&mut snap) {
            let _ = fs::remove_file(&dst);
            return Err(e.to_string());
        }
        let keep = self
            .store
            .get_setting("snapshots_keep")
            .ok()
            .and_then(|s| s.parse::<usize>().ok())
            .unwrap_or(5);
        if keep > 0
            && let Ok(all) = self.store.snapshots(profile_id)
            && all.len() > keep
        {
            for old in all.into_iter().skip(keep) {
                let _ = fs::remove_file(snap_dir.join(&old.file));
                let _ = self.store.delete_snapshot(old.id);
            }
        }
        self.notify("snapshots");
        Ok(snap)
    }

    pub fn restore_snapshot(&self, snap_id: i64) -> Result<u64, String> {
        let snap = self
            .store
            .get_snapshot(snap_id)
            .map_err(|e| e.to_string())?;
        if self.launcher.is_running_or_starting(&snap.profile_id) {
            return Err("snapshot_profile_running: close the profile before restoring a snapshot".into());
        }
        let mut key = self.snapshot_key()?;
        let path = self.dirs.profile_snapshots(&snap.profile_id).join(&snap.file);
        let file = fs::File::open(&path).map_err(|e| e.to_string())?;
        let dst = self.dirs.profile(&snap.profile_id);
        let staging = self
            .dirs
            .profiles()
            .join(format!(".restore-{}-{}", snap.profile_id, Self::random_id()));
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
        let res = snapshot::restore_dir(std::io::BufReader::new(file), &staging, &key);
        key.zeroize();
        let bytes = match res {
            Ok(n) => n,
            Err(e) => {
                let _ = fs::remove_dir_all(&staging);
                return Err(e);
            }
        };
        let backup_old = self
            .dirs
            .profiles()
            .join(format!(".old-{}-{}", snap.profile_id, Self::random_id()));
        if dst.exists() {
            fs::rename(&dst, &backup_old).map_err(|e| {
                let _ = fs::remove_dir_all(&staging);
                format!("swap profile dir: {e}")
            })?;
        }
        if let Err(e) = fs::rename(&staging, &dst) {
            if backup_old.exists() {
                let _ = fs::rename(&backup_old, &dst);
            }
            let _ = fs::remove_dir_all(&staging);
            return Err(format!("activate restored snapshot: {e}"));
        }
        if backup_old.exists() {
            let _ = fs::remove_dir_all(&backup_old);
        }
        Ok(bytes)
    }

    fn snapshot_key(&self) -> Result<Vec<u8>, String> {
        // Only mint a fresh key on SecretNotFound; never overwrite an existing key on transient vault errors.
        match self.secrets.get(SERVICE_SNAPSHOT_KEY, "app") {
            Ok(k) if k.len() == 32 => Ok(k),
            Ok(_) => Err("stored snapshot key is corrupted (wrong length)".into()),
            Err(StorageError::SecretNotFound) => {
                let mut key = vec![0u8; 32];
                getrandom::getrandom(&mut key).map_err(|e| e.to_string())?;
                self.secrets
                    .set(SERVICE_SNAPSHOT_KEY, "app", &key)
                    .map_err(|e| e.to_string())?;
                Ok(key)
            }
            Err(e) => Err(format!("read snapshot key: {e}")),
        }
    }

    pub fn import_bookmarks(
        &self,
        profile_id: &str,
        folder: &str,
        html: &[u8],
    ) -> Result<usize, String> {
        if self.launcher.is_running_or_starting(profile_id) {
            return Err("close the profile before importing bookmarks".into());
        }
        let (root, n) = bookmarks::parse(html)?;
        bookmarks::add_to_profile(&self.dirs.profile(profile_id), folder, &root)?;
        Ok(n)
    }

    pub fn parse_cookies_preview(&self, raw: &[u8]) -> Result<CookieImport, String> {
        let (cs, skipped) = cookies::parse(raw)?;
        let domains = cookies::top_domains(&cs, 5);
        Ok(CookieImport {
            imported: cs.len(),
            skipped,
            domains,
            site_mismatch: String::new(),
        })
    }

    // --- Mobile & APK Multi-Account (with Phase 1+2 Lords Mobile Optimizations) ---

    pub fn build_mobile_row(
        &self,
        d: MobileDevice,
        running: &HashMap<String, mobile_engine::types::MobileRun>,
    ) -> MobileRow {
        let run = running.get(&d.id);
        let play_protect = if d.play_protect_json.is_empty() {
            None
        } else {
            serde_json::from_str::<PlayProtectInfo>(&d.play_protect_json).ok()
        };
        let landscape = self.avo.is_landscape(&d.id);
        let afk_background = self.avo.is_afk_background(&d.id);
        MobileRow {
            state: run
                .map(|r| r.state.clone())
                .unwrap_or_else(|| "stopped".into()),
            error: run.map(|r| r.error.clone()).unwrap_or_default(),
            adb_port: run.map(|r| r.adb_port).unwrap_or(0),
            landscape,
            afk_background,
            play_protect,
            device: d,
        }
    }

    pub fn list_mobile_devices(&self, filter: &ProfileFilter) -> Result<Vec<MobileRow>, String> {
        let devices = self
            .store
            .list_mobile_devices(filter)
            .map_err(|e| e.to_string())?;
        let running: HashMap<String, mobile_engine::types::MobileRun> = self
            .avo
            .running_devices()
            .into_iter()
            .map(|r| (r.device_id.clone(), r))
            .collect();

        Ok(devices
            .into_iter()
            .filter(|d| d.notes != APK_HOST_NOTES && d.apk_package.is_empty())
            .map(|d| self.build_mobile_row(d, &running))
            .collect())
    }

    pub fn create_mobile_device(&self, input: &MobileInput) -> Result<MobileDevice, String> {
        self.require_pro()?;
        let preset = if input.preset.is_empty() {
            "balanced".to_string()
        } else {
            input.preset.clone()
        };
        let with_gms = input.with_gms.unwrap_or(preset != "automation");
        let identity_json = input
            .identity_template
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .map(Self::build_identity_json)
            .unwrap_or_default();
        let mut d = MobileDevice {
            id: Self::random_id(),
            name: if input.name.trim().is_empty() {
                "Android Device".into()
            } else {
                input.name.trim().to_string()
            },
            driver: "avo".into(),
            platform: "android".into(),
            proxy_id: input.proxy_id.clone(),
            ram_mb: if input.ram_mb > 0 { input.ram_mb } else { 3072 },
            cpus: if input.cpus > 0 { input.cpus } else { 2 },
            preset,
            screen_w: if input.screen_w > 0 {
                input.screen_w
            } else {
                DEFAULT_MOBILE_SCREEN_W
            },
            screen_h: if input.screen_h > 0 {
                input.screen_h
            } else {
                DEFAULT_MOBILE_SCREEN_H
            },
            density: if input.density > 0 {
                input.density
            } else {
                DEFAULT_MOBILE_DENSITY
            },
            with_gms,
            identity_json,
            notes: input.notes.clone(),
            tags: input.tags.clone(),
            pinned: input.pinned,
            ..Default::default()
        };
        self.store
            .create_mobile_device(&mut d)
            .map_err(|e| e.to_string())?;
        self.notify("mobile");
        Ok(d)
    }

    pub fn build_identity_json(template: &str) -> String {
        let t = template.trim();
        if t.starts_with('{') {
            return t.to_string();
        }
        let android_id = Self::random_id();
        let serial = format!("AP{}", Self::random_id().to_ascii_uppercase());
        serde_json::json!({
            "template": t,
            "android_id": android_id,
            "serial": serial,
        })
        .to_string()
    }

    pub fn apk_account_profile(pkg: &str, name: &str, with_gms: bool) -> MobileDevice {
        MobileDevice {
            id: Self::random_id(),
            name: name.to_string(),
            driver: "avo".into(),
            platform: "android".into(),
            ram_mb: APK_ACCOUNT_RAM_MB,
            cpus: APK_ACCOUNT_CPUS,
            preset: "afk".into(),
            screen_w: APK_ACCOUNT_SCREEN_W,
            screen_h: APK_ACCOUNT_SCREEN_H,
            density: APK_ACCOUNT_DENSITY,
            with_gms,
            apk_package: pkg.to_string(),
            identity_json: Self::build_identity_json("random"),
            ..Default::default()
        }
    }

    pub fn clone_apk_to_mobile(
        &self,
        pkg: &str,
        base_name: &str,
        count: usize,
        with_gms: bool,
        mode: &str,
        auto_proxy: bool,
    ) -> Result<Vec<MobileDevice>, String> {
        self.require_pro()?;
        Self::validate_package_name(pkg)?;
        let n = count.clamp(1, 50);
        let free_proxies = if auto_proxy {
            self.free_proxy_ids()
        } else {
            Vec::new()
        };
        let host_id = if mode == "clone" {
            let hid = self.apk_host_device_id();
            if let Some(ref h) = hid
                && self.avo.is_running_or_starting(h)
            {
                return Err("mobile_running: stop the APK host before cloning accounts".into());
            }
            hid
        } else {
            None
        };
        let mut created = Vec::with_capacity(n);
        for i in 0..n {
            let name = if n <= 1 {
                base_name.to_string()
            } else {
                format!("{base_name} #{}", i + 1)
            };
            let mut dev = Self::apk_account_profile(pkg, &name, with_gms);
            if auto_proxy && i < free_proxies.len() {
                dev.proxy_id = free_proxies[i].clone();
            }
            self.store
                .create_mobile_device(&mut dev)
                .map_err(|e| e.to_string())?;
            if let Some(ref hid) = host_id {
                if let Err(e) = self.avo.clone_instance(hid, &dev.id) {
                    let _ = self.store.purge_mobile_device(&dev.id);
                    return Err(format!("clone APK host disk: {e}"));
                }
                let marker = self.dirs.mobile_device(&dev.id).join("inst/.reset_google_ids");
                let _ = fs::write(marker, b"1");
            }
            created.push(dev);
        }
        self.notify("mobile");
        self.notify("apk");
        Ok(created)
    }

    pub fn validate_package_name(pkg: &str) -> Result<(), String> {
        let p = pkg.trim();
        if p.is_empty()
            || p.len() > 128
            || !p.contains('.')
            || !p
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'_')
        {
            return Err(format!("invalid Android package name: {pkg:?}"));
        }
        Ok(())
    }

    pub fn list_apk_accounts(&self, pkg: &str) -> Result<Vec<ApkAccountRow>, String> {
        let devices = self
            .store
            .list_mobile_devices(&ProfileFilter::default())
            .map_err(|e| e.to_string())?;
        let running: HashMap<String, mobile_engine::types::MobileRun> = self
            .avo
            .running_devices()
            .into_iter()
            .map(|r| (r.device_id.clone(), r))
            .collect();
        Ok(devices
            .into_iter()
            .filter(|d| {
                d.notes != APK_HOST_NOTES
                    && !d.apk_package.is_empty()
                    && (pkg.is_empty() || d.apk_package == pkg)
            })
            .map(|d| {
                let package = d.apk_package.clone();
                let row = self.build_mobile_row(d, &running);
                ApkAccountRow { row, package }
            })
            .collect())
    }

    pub(crate) async fn lock_mobile_launch(&self, id: &str) -> tokio::sync::OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.mobile_launch_locks.lock().unwrap();
            locks.retain(|_, lock| Arc::strong_count(lock) > 1);
            locks.entry(id.to_owned()).or_default().clone()
        };
        lock.lock_owned().await
    }

    pub async fn start_mobile_device(&self, id: &str) -> Result<MobileStart, String> {
        let _launch = self.lock_mobile_launch(id).await;
        self.start_mobile_device_with_window(id, true).await
    }

    pub async fn start_mobile_device_headless(&self, id: &str) -> Result<MobileStart, String> {
        let _launch = self.lock_mobile_launch(id).await;
        self.start_mobile_device_with_window(id, false).await
    }

    pub(crate) async fn start_mobile_device_with_window(
        &self,
        id: &str,
        open_window: bool,
    ) -> Result<MobileStart, String> {
        self.require_pro()?;
        let mut dev_rec = self
            .store
            .get_mobile_device(id)
            .map_err(|e| e.to_string())?;
        if normalize_legacy_apk_screen(&mut dev_rec) {
            let _ = self.store.update_mobile_device(&dev_rec);
        }
        let upstream = self.resolve_mobile_upstream(&dev_rec.proxy_id)?;
        let mut opts = StartOptions {
            headless: !open_window,
            ..Default::default()
        };
        if !dev_rec.proxy_id.is_empty()
            && let Ok(px) = self.store.get_proxy(&dev_rec.proxy_id)
        {
            opts.timezone = px.timezone.clone();
            opts.country = px.country.clone();
            if !px.country.is_empty() {
                opts.locale = Self::country_locale(&px.country).1.to_string();
            }
            opts.lat = px.lat;
            opts.lon = px.lon;
            opts.badge = Some(ViewBadge {
                country: px.country.clone(),
                label: px.label.clone(),
                status: if px.failed_at.is_empty() {
                    "ok".into()
                } else {
                    "error".into()
                },
            });
        }

        let dev = Device::from(&dev_rec);
        let run = self.avo.start_with_options(&dev, upstream, opts).await?;
        let _ = self.store.mark_mobile_opened(id);
        let _ = self.store.put_mobile_launch(&storage_core::store::MobileLaunch {
            device_id: dev_rec.id.clone(),
            pid: run.pid,
            pid_start_time: run.pid_start_time.clone(),
            adb_port: run.adb_port as i32,
            relay_port: run.relay_port as i32,
            started_at: String::new(),
        });

        // Post-boot Google ID reset if cloned with reset_google_ids=true, Play Store bloat trim,
        // and automatic sync of newer local APK package upgrades onto multi-account clones.
        let reset_marker = self.dirs.mobile_device(id).join("inst/.reset_google_ids");
        let needs_reset = reset_marker.exists();
        let trim_bloat = !dev_rec.apk_package.is_empty() || dev_rec.preset == "afk";
        let apk_sync = if !dev_rec.apk_package.is_empty()
            && let Ok(rec) = self.store.get_mobile_apk(&dev_rec.apk_package)
            && rec.version_code > 0
            && !rec.file_path.is_empty()
            && Path::new(&rec.file_path).exists()
        {
            Some((rec.package, rec.version_code as i64, std::path::PathBuf::from(rec.file_path)))
        } else {
            None
        };
        if (needs_reset || trim_bloat || apk_sync.is_some())
            && let Some(adb) = self.avo.adb_for(id)
        {
            tokio::spawn(async move {
                if adb.wait_boot(mobile_engine::adb::BOOT_TIMEOUT).await.is_ok() {
                    if needs_reset {
                        let _ = adb
                            .shell(
                                "pm clear com.google.android.gms; pm clear com.google.android.gsf; \
                                 pm clear com.android.vending; \
                                 settings put secure android_id $(head -c 8 /dev/urandom | od -An -tx1 | tr -d ' \\n')",
                                Duration::from_secs(20),
                            )
                            .await;
                        let _ = fs::remove_file(&reset_marker);
                    }
                    if trim_bloat {
                        let _ = adb
                            .shell(
                                "cmd appops set com.android.vending RUN_IN_BACKGROUND ignore; \
                                 cmd appops set com.android.vending RUN_ANY_IN_BACKGROUND ignore; \
                                 am set-inactive com.android.vending true; \
                                 am force-stop com.android.vending; \
                                 device_config put activity_manager max_cached_processes 4",
                                Duration::from_secs(15),
                            )
                            .await;
                    }
                    if let Some((pkg, want_code, apk_path)) = apk_sync {
                        let installed_code = adb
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
                        if installed_code > 0 && installed_code < want_code {
                            let _ = adb.install_package(&apk_path).await;
                        }
                    }
                }
            });
        }

        self.notify("mobile");
        let avail_mb = sys::host_memory().map(|m| m.avail_bytes >> 20).unwrap_or(8192);
        let warning = if avail_mb < 2048 {
            "ram_tight".to_string()
        } else {
            String::new()
        };
        Ok(MobileStart { warning })
    }

    pub async fn stop_mobile_device(&self, id: &str) -> Result<(), String> {
        self.avo.stop(id).await?;
        let _ = self.store.delete_mobile_launch(id);
        self.notify("mobile");
        Ok(())
    }

    pub fn inspect_apk(&self, path: &Path) -> Result<ApkInspect, String> {
        let res = apk::inspect_file(path)?;
        let size_bytes = fs::metadata(path).map(|m| m.len() as i64).unwrap_or(0);
        let host_abi = if cfg!(target_arch = "aarch64") {
            "arm64-v8a"
        } else {
            "x86_64"
        };
        let abi_compatible = res.abis.is_empty() || res.abis.iter().any(|a| a == host_abi);
        let abi_warning = if abi_compatible {
            String::new()
        } else {
            format!("APK ABIs ({}) do not match host ({host_abi})", res.abis.join(", "))
        };
        Ok(ApkInspect {
            file_path: path.to_string_lossy().into_owned(),
            size_bytes,
            package: res.package,
            label: res.label,
            version_name: res.version_name,
            version_code: res.version_code as i64,
            min_sdk: res.min_sdk,
            target_sdk: res.target_sdk,
            launch_activity: res.launch_activity,
            orientation: res.orientation,
            abis: res.abis,
            is_split_bundle: res.is_split_bundle,
            icon_data: res.icon_data_url,
            abi_compatible,
            abi_warning,
        })
    }

    pub fn add_apk(&self, input: &ApkInput) -> Result<MobileAPK, String> {
        self.require_pro()?;
        let info = apk::inspect_file(Path::new(&input.file_path))?;
        if info.package.is_empty() {
            return Err("APK manifest has no package name".into());
        }
        Self::validate_package_name(&info.package)?;
        let identity_json = if input.identity_template.trim().is_empty() {
            String::new()
        } else {
            Self::build_identity_json(&input.identity_template)
        };
        let mut rec = MobileAPK {
            package: info.package.clone(),
            label: if input.label.trim().is_empty() {
                info.label
            } else {
                input.label.trim().to_string()
            },
            version_name: info.version_name,
            version_code: info.version_code,
            launch_activity: info.launch_activity,
            orientation: if input.orientation.is_empty() {
                info.orientation
            } else {
                input.orientation.clone()
            },
            abis: info.abis,
            file_path: input.file_path.clone(),
            icon_data: info.icon_data_url,
            device_id: input.device_id.clone(),
            proxy_id: input.proxy_id.clone(),
            identity_json,
            notes: input.notes.clone(),
            ..Default::default()
        };
        self.store
            .upsert_mobile_apk(&mut rec)
            .map_err(|e| e.to_string())?;
        if input.create_shortcut
            && let Ok(path) = self.create_apk_shortcut(&rec.package)
        {
            rec.shortcut_path = path;
            let _ = self.store.upsert_mobile_apk(&mut rec);
        }
        self.notify("apk");
        Ok(rec)
    }

    pub fn mobile_availability(&self) -> MobileAvailability {
        let pro = self.pro_status().active;
        let device_count = self
            .store
            .list_mobile_devices(&ProfileFilter::default())
            .map(|v| {
                v.into_iter()
                    .filter(|d| d.notes != APK_HOST_NOTES && d.apk_package.is_empty())
                    .count()
            })
            .unwrap_or(0);
        match self.avo.runtime() {
            Some(rt) => {
                let image_ready = rt.image_dir.is_dir();
                let ready = image_ready;
                let install = InstallStatus {
                    runtime: Component {
                        engine: "avo".into(),
                        installed: rt.engine_version.clone(),
                        latest: rt.engine_version.clone(),
                    },
                    image: Component {
                        engine: "avo-image".into(),
                        installed: if image_ready {
                            rt.image_version.clone()
                        } else {
                            String::new()
                        },
                        latest: rt.image_version.clone(),
                    },
                    can_update: false,
                };
                let choice = MobileEngineChoice {
                    driver: "avo".into(),
                    kind: "builtin".into(),
                    default: true,
                    ready,
                    device_count,
                    reason: if ready { String::new() } else { "image_missing".into() },
                    message: if ready {
                        String::new()
                    } else {
                        "Android system image not installed".into()
                    },
                    install: Some(install.clone()),
                };
                MobileAvailability {
                    install: Some(install.clone()),
                    engines: vec![install],
                    choices: vec![choice],
                    supported: true,
                    driver: "avo".into(),
                    pro,
                    ready,
                    reason: if ready { String::new() } else { "image_missing".into() },
                    message: if ready {
                        String::new()
                    } else {
                        "Android system image not installed".into()
                    },
                }
            }
            None => {
                let supported = cfg!(any(target_os = "macos", target_os = "windows"));
                let install = InstallStatus {
                    runtime: Component {
                        engine: "avo".into(),
                        installed: String::new(),
                        latest: String::new(),
                    },
                    image: Component {
                        engine: "avo-image".into(),
                        installed: String::new(),
                        latest: String::new(),
                    },
                    can_update: false,
                };
                MobileAvailability {
                    install: Some(install.clone()),
                    engines: vec![install],
                    choices: vec![MobileEngineChoice {
                        driver: "avo".into(),
                        kind: "builtin".into(),
                        default: true,
                        ready: false,
                        device_count,
                        reason: "runtime_missing".into(),
                        message: "AnyMobile runtime is not installed".into(),
                        install: None,
                    }],
                    supported,
                    driver: "avo".into(),
                    pro,
                    ready: false,
                    reason: "runtime_missing".into(),
                    message: "AnyMobile runtime is not installed".into(),
                }
            }
        }
    }

    pub fn mobile_host_stats(&self) -> HostStats {
        let mem = sys::host_memory().unwrap_or_default();
        let running = self.avo.running_devices();
        let perf = self.perf_mode.lock().unwrap().clone();
        let avail_mb = mem.avail_bytes >> 20;
        let rec_extra = ((avail_mb.saturating_sub(2048)) / 2048).max(0) as usize;
        HostStats {
            total_ram_mb: mem.total_bytes >> 20,
            used_ram_mb: mem.used_bytes >> 20,
            available_ram_mb: avail_mb,
            cpu_percent: sys::host_cpu_percent(),
            cpu_cores: std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4),
            running_devices: running.len(),
            afk_devices: self.avo.afk_count(),
            recommended_extra: rec_extra,
            eco_mode: perf != "normal",
            perf_mode: perf,
            focus_audio: self.avo.focus_audio(),
            hotkeys_enabled: *self.hotkeys_enabled.lock().unwrap(),
        }
    }

    pub fn set_mobile_perf_mode(&self, mode: &str) -> Result<(), String> {
        let m = match mode {
            "eco" | "afk" => mode,
            _ => "normal",
        };
        *self.perf_mode.lock().unwrap() = m.to_string();
        self.avo.set_perf_mode(m);
        self.store
            .set_setting("mobile_perf_mode", m)
            .map_err(|e| e.to_string())?;
        self.notify("settings");
        Ok(())
    }

    pub fn set_mobile_focus_audio(&self, on: bool) -> Result<(), String> {
        self.avo.set_focus_audio(on);
        self.store
            .set_setting("mobile_focus_audio", if on { "1" } else { "0" })
            .map_err(|e| e.to_string())?;
        self.notify("settings");
        Ok(())
    }

    pub fn set_mobile_hotkeys_enabled(&self, on: bool) -> Result<(), String> {
        *self.hotkeys_enabled.lock().unwrap() = on;
        self.avo.set_hotkeys_enabled(on);
        self.store
            .set_setting("mobile_hotkeys_enabled", if on { "1" } else { "0" })
            .map_err(|e| e.to_string())?;
        self.notify("settings");
        Ok(())
    }

    // --- System, Settings, Storage, API Token, Engines ---

    pub fn defaults(&self) -> Defaults {
        Defaults {
            engine: self
                .store
                .get_setting("default_engine")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "anybrowser".into()),
            site: self
                .store
                .get_setting("default_site")
                .unwrap_or_default(),
            proxy: self
                .store
                .get_setting("default_proxy")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "auto".into()),
            on_open: self
                .store
                .get_setting(SETTING_ON_OPEN)
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "start".into()),
        }
    }

    pub fn set_defaults(&self, d: &Defaults) -> Result<(), String> {
        let proxy = match d.proxy.as_str() {
            "auto" | "none" | "" => {
                if d.proxy.is_empty() {
                    "auto"
                } else {
                    d.proxy.as_str()
                }
            }
            other => return Err(format!("invalid default proxy mode: {other}")),
        };
        let on_open = match d.on_open.as_str() {
            "start" | "restore" | "fresh" | "" => {
                if d.on_open.is_empty() {
                    "start"
                } else {
                    d.on_open.as_str()
                }
            }
            other => return Err(format!("invalid onOpen mode: {other}")),
        };
        if !d.engine.is_empty() && !self.engines.iter().any(|e| e.id() == d.engine) {
            return Err(format!("unknown browser engine: {}", d.engine));
        }
        self.store
            .set_setting("default_engine", &d.engine)
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting("default_site", &d.site)
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting("default_proxy", proxy)
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting(SETTING_ON_OPEN, on_open)
            .map_err(|e| e.to_string())?;
        self.notify("settings");
        Ok(())
    }

    pub fn api_settings(&self) -> ApiSettings {
        let enabled = self.store.get_setting("api_enabled").unwrap_or_default() != "0";
        let port = self
            .store
            .get_setting("api_port")
            .ok()
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|&p| p > 0)
            .unwrap_or(51525);
        // Legacy Go v2.0.x stored this under "agent_manage"; fall back to "api_agent_manage".
        let agent_manage = match self.store.get_setting("agent_manage").ok().filter(|v| !v.is_empty()) {
            Some(v) => v == "1",
            None => self.store.get_setting("api_agent_manage").unwrap_or_default() == "1",
        };
        let agent_mute_audio =
            self.store.get_setting(SETTING_AGENT_MUTE_AUDIO).unwrap_or_default() != "0";
        ApiSettings {
            enabled,
            port,
            agent_manage,
            agent_mute_audio,
        }
    }

    pub fn set_api_settings(&self, s: &ApiSettings) -> Result<(), String> {
        self.store
            .set_setting("api_enabled", if s.enabled { "1" } else { "0" })
            .map_err(|e| e.to_string())?;
        if s.port > 0 {
            self.store
                .set_setting("api_port", &s.port.to_string())
                .map_err(|e| e.to_string())?;
        }
        self.store
            .set_setting(
                "agent_manage",
                if s.agent_manage { "1" } else { "0" },
            )
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting(
                SETTING_AGENT_MUTE_AUDIO,
                if s.agent_mute_audio { "1" } else { "0" },
            )
            .map_err(|e| e.to_string())?;
        self.notify("settings");
        Ok(())
    }

    pub fn ensure_api_token(&self) -> Result<String, String> {
        // Legacy Go v2.0.x stored the Local API / MCP token under account "app".
        if let Ok(b) = self.secrets.get(SERVICE_API_TOKEN, "app")
            && let Ok(s) = String::from_utf8(b)
            && !s.is_empty()
        {
            return Ok(s);
        }
        self.rotate_api_token()
    }

    pub fn rotate_api_token(&self) -> Result<String, String> {
        let mut raw = [0u8; 24];
        getrandom::getrandom(&mut raw).map_err(|e| e.to_string())?;
        let tok = format!("ap_{}", hex::encode(raw));
        self.secrets
            .set(SERVICE_API_TOKEN, "app", tok.as_bytes())
            .map_err(|e| e.to_string())?;
        let _ = self.secrets.delete(SERVICE_API_TOKEN, "local");
        Ok(tok)
    }

    pub fn orphan_ids(&self) -> Vec<String> {
        let profiles_dir = self.dirs.profiles();
        let known: HashSet<String> = self
            .store
            .list_profiles(&ProfileFilter::default())
            .unwrap_or_default()
            .into_iter()
            .chain(
                self.store
                    .list_profiles(&ProfileFilter {
                        trashed: true,
                        ..Default::default()
                    })
                    .unwrap_or_default(),
            )
            .map(|p| p.id)
            .collect();
        let mut out = Vec::new();
        if let Ok(ents) = fs::read_dir(&profiles_dir) {
            for e in ents.flatten() {
                if let Some(name) = e.file_name().to_str()
                    && !name.starts_with('.')
                    && !known.contains(name)
                {
                    out.push(name.to_string());
                }
            }
        }
        out.sort();
        out
    }

    pub fn storage_info(&self) -> StorageInfo {
        let profiles_dir = self.dirs.profiles();
        let engines_dir = self.dirs.engines();
        let mobile_devices_dir = self.dirs.mobile_devices();
        let mobile_runtime_dir = self.dirs.mobile_runtime();
        let apk_cache_dir = self.dirs.mobile().join("apks");
        let uploads_dir = self.dirs.uploads();
        let logs_dir = self.dirs.logs();

        let profiles_bytes = disk::unique_dir_size(&[profiles_dir.as_path()]);
        let engines_bytes = disk::unique_dir_size(&[engines_dir.as_path()]);
        let mobile_bytes = disk::unique_dir_size(&[mobile_devices_dir.as_path()]);
        let mobile_runtime_bytes = disk::unique_dir_size(&[mobile_runtime_dir.as_path()]);
        let apk_cache_bytes = disk::unique_dir_size(&[apk_cache_dir.as_path()]);
        let snapshots_bytes = self.store.snapshot_bytes().unwrap_or(0);
        let uploads_bytes = disk::unique_dir_size(&[uploads_dir.as_path()]);
        let logs_bytes = disk::unique_dir_size(&[logs_dir.as_path()]);

        let orphans: Vec<Orphan> = self
            .orphan_ids()
            .into_iter()
            .map(|id| {
                let p = profiles_dir.join(&id);
                let bytes = disk::unique_dir_size(&[p.as_path()]);
                Orphan { id, bytes }
            })
            .collect();

        let total_bytes = profiles_bytes
            + snapshots_bytes
            + mobile_bytes
            + mobile_runtime_bytes
            + engines_bytes
            + apk_cache_bytes
            + uploads_bytes
            + logs_bytes;
        StorageInfo {
            profiles_bytes,
            snapshots_bytes,
            mobile_bytes,
            mobile_runtime_bytes,
            engines_bytes,
            apk_cache_bytes,
            uploads_bytes,
            logs_bytes,
            total_bytes,
            orphans,
        }
    }

    pub fn engines_info(&self) -> Vec<EngineInfo> {
        let def = self.defaults().engine;
        self.engines
            .iter()
            .map(|e| EngineInfo {
                status: e.status(""),
                default: e.id() == def,
            })
            .collect()
    }

    pub fn semver_newer(candidate: &str, current: &str) -> bool {
        let parse = |s: &str| -> Option<((u64, u64, u64), Option<String>)> {
            let trimmed = s.trim().trim_start_matches('v');
            let (core, pre) = match trimmed.split_once('-') {
                Some((c, p)) => (c, Some(p.to_string())),
                None => (trimmed, None),
            };
            let mut it = core.split('.');
            let major = it.next()?.parse().ok()?;
            let minor = it.next().unwrap_or("0").parse().ok()?;
            let patch = it.next().unwrap_or("0").parse().ok()?;
            Some(((major, minor, patch), pre))
        };
        match (parse(candidate), parse(current)) {
            (Some((c_ver, c_pre)), Some((cur_ver, cur_pre))) => {
                if c_ver != cur_ver {
                    return c_ver > cur_ver;
                }
                match (c_pre, cur_pre) {
                    (None, Some(_)) => true, // stable > prerelease of same version
                    (Some(_), None) => false,
                    (Some(a), Some(b)) => a > b,
                    (None, None) => false,
                }
            }
            _ => false,
        }
    }

    pub fn update_status(&self) -> UpdateStatus {
        let latest = self
            .store
            .get_setting("update_latest")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| self.version.clone());
        let date = self.store.get_setting("update_date").unwrap_or_default();
        let notes = self.store.get_setting("update_notes").unwrap_or_default();
        let checked_at = self
            .store
            .get_setting("update_checked_at")
            .unwrap_or_default();
        let ready = self.store.get_setting("update_ready").unwrap_or_default() == "1";
        let available = Self::semver_newer(&latest, &self.version);
        UpdateStatus {
            current: self.version.clone(),
            latest,
            date,
            notes,
            available,
            checked_at,
            auto: self.store.get_setting("update_auto").unwrap_or_default() != "0",
            ready,
        }
    }

    pub fn max_concurrent_launches(&self) -> i32 {
        self.store
            .get_setting(SETTING_MAX_CONCURRENT_LAUNCHES)
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0)
    }

    pub fn set_profile_order(&self, ids: &[String]) -> Result<(), String> {
        const MAX_ORDER: usize = 100_000;
        let existing: HashSet<String> = self
            .store
            .list_profiles(&ProfileFilter::default())
            .map_err(|e| e.to_string())?
            .into_iter()
            .map(|p| p.id)
            .collect();
        let mut seen = HashSet::new();
        let mut clean = Vec::with_capacity(ids.len().min(MAX_ORDER));
        for id in ids {
            if clean.len() >= MAX_ORDER {
                break;
            }
            if existing.contains(id) && seen.insert(id.clone()) {
                clean.push(id.clone());
            }
        }
        let raw = serde_json::to_string(&clean).map_err(|e| e.to_string())?;
        self.store
            .set_setting(SETTING_PROFILE_ORDER, &raw)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn diagnostics(&self) -> String {
        let stats = self.mobile_host_stats();
        format!(
            "AnyProfile {} (Rust/Tauri)\nOS: {}\nRAM: {} MB avail / {} MB total\nCPUs: {}\nProfiles: {}\nRunning VMs: {}\n",
            self.version,
            sys::os_version(),
            stats.available_ram_mb,
            stats.total_ram_mb,
            stats.cpu_cores,
            self.store.profile_count().unwrap_or(0),
            stats.running_devices,
        )
    }

    #[allow(dead_code)]
    fn _keep_types(_: &Account, _: &Template) {}
}
