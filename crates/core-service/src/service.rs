// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Cursor;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use browser_agent::automation::FlowStore;
use browser_agent::hub::Hub;
use browser_engine::engine::{AnyBrowserEngine, BrowserEngine};
use browser_engine::launcher::{self, Launcher};
use browser_engine::{bookmarks, cookies, extension, netproxy, site, snapshot};
use mobile_engine::apk;
use mobile_engine::avo::AvoDriver;
use mobile_engine::drivers::{PhysicalDriver, SyncCoordinator};
use mobile_engine::realtime::RealtimeHub;
use mobile_engine::types::Device;
use native_bridge::{disk, sys};
use storage_core::secrets::{
    SERVICE_ACCOUNT_PASSWORD, SERVICE_API_TOKEN, SERVICE_PROXY, SERVICE_SNAPSHOT_KEY, SERVICE_TOTP,
    SecretStore,
};
use storage_core::store::{
    Account, CustomSite, Extension, Folder, MobileAPK, MobileDevice, Profile, ProfileFilter, Proxy,
    SETTING_AGENT_MUTE_AUDIO, SETTING_MAX_CONCURRENT_LAUNCHES, SETTING_ON_OPEN,
    SETTING_PROFILE_ORDER, Snapshot, Template,
};
use storage_core::{Dirs, Store, totp};

use crate::dto::*;

pub const APK_ACCOUNT_SCREEN_W: i32 = 480;
pub const APK_ACCOUNT_SCREEN_H: i32 = 854;
pub const APK_ACCOUNT_DENSITY: i32 = 180;
pub const APK_ACCOUNT_RAM_MB: i32 = 3072;
pub const APK_ACCOUNT_CPUS: i32 = 2;

pub type DataChangedCb = Arc<dyn Fn(&str) + Send + Sync>;

pub struct RecordingMacroState {
    pub id: String,
    pub name: String,
    pub device_id: String,
    pub last_event_at: Instant,
    pub steps: Vec<crate::ops::MacroStep>,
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

        let svc = Arc::new(Self {
            flows: FlowStore::new(dirs.root.join("flows")),
            store,
            secrets,
            dirs,
            engines,
            launcher,
            agent_hub: Arc::new(Hub::new(Duration::from_secs(30))),
            avo,
            physical,
            realtime: Arc::new(RealtimeHub::new()),
            sync: Arc::new(SyncCoordinator::default()),
            version: version.into(),
            recording_macro: Mutex::new(None),
            macro_cancel: Arc::new(AtomicBool::new(false)),
            on_change: on_change.unwrap_or_else(|| Arc::new(|_| {})),
            perf_mode: Mutex::new(if saved_perf.is_empty() {
                "normal".into()
            } else {
                saved_perf
            }),
            hotkeys_enabled: Mutex::new(true),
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

    // --- Profiles ---

    pub fn list_profiles(&self, filter: &ProfileFilter) -> Result<Vec<ProfileRow>, String> {
        let profiles = self
            .store
            .list_profiles(filter)
            .map_err(|e| e.to_string())?;
        let proxies: HashMap<String, Proxy> = self
            .store
            .list_proxies()
            .unwrap_or_default()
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
        let exits = self.store.latest_exits(&ids).unwrap_or_default();
        let checks_map = self.store.latest_checks(&ids).unwrap_or_default();

        let mut rows = Vec::with_capacity(profiles.len());
        for p in profiles {
            let run = running.get(&p.id);
            let px = proxies.get(&p.proxy_id);
            let pair = exits.get(&p.id);
            let last_exit_ip = pair.map(|x| x[0].exit_ip.clone()).unwrap_or_default();
            let prev_exit_ip = pair.map(|x| x[1].exit_ip.clone()).unwrap_or_default();
            let ip_changed = !last_exit_ip.is_empty()
                && !prev_exit_ip.is_empty()
                && last_exit_ip != prev_exit_ip;
            let checks = checks_map
                .get(&p.id)
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default();
            rows.push(ProfileRow {
                state: run
                    .map(|r| format!("{:?}", r.state).to_ascii_lowercase())
                    .unwrap_or_else(|| "stopped".into()),
                mode: run
                    .and_then(|r| r.mode)
                    .map(|m| format!("{:?}", m).to_ascii_lowercase())
                    .unwrap_or_default(),
                pid: run.map(|r| r.pid).unwrap_or(0),
                cdp_port: run.map(|r| r.cdp_port).unwrap_or(0),
                error: run.map(|r| r.error.clone()).unwrap_or_default(),
                proxy_label: px.map(|x| x.label.clone()).unwrap_or_default(),
                proxy_country: px.map(|x| x.country.clone()).unwrap_or_default(),
                last_exit_ip,
                last_exit_country: pair.map(|x| x[0].exit_country.clone()).unwrap_or_default(),
                last_exit_error: pair.map(|x| x[0].exit_error.clone()).unwrap_or_default(),
                ip_changed,
                checks,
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
        let items = self.list_profiles(&filter)?;
        Ok(ProfilePage {
            items,
            total,
            offset,
            limit,
        })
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
            .or_else(|| self.engines.first())
            .ok_or("no browser engine registered")?;
        let ident = eng.new_identity(0)?;
        let eng_ver = eng
            .releases()
            .into_iter()
            .next()
            .map(|r| r.version)
            .unwrap_or_default();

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
            proxy_id: input.proxy_id.clone(),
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
            start_url: input.start_url.clone(),
            notes: input.notes.clone(),
            tags: input.tags.clone(),
            folder_id: input.folder_id.clone(),
            ..Default::default()
        };
        self.store
            .create_profile(&mut p)
            .map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(p)
    }

    pub fn update_profile(&self, p: &Profile) -> Result<(), String> {
        self.store.update_profile(p).map_err(|e| e.to_string())?;
        self.notify("profiles");
        Ok(())
    }

    pub fn trash_profile(&self, id: &str) -> Result<(), String> {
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
        self.store.purge_profile(id).map_err(|e| e.to_string())?;
        let dir = self.dirs.profile(id);
        if dir.exists() {
            let _ = fs::remove_dir_all(dir);
        }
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

    pub fn list_proxies(&self) -> Result<Vec<ProxyRow>, String> {
        let proxies = self.store.list_proxies().map_err(|e| e.to_string())?;
        let usage = self.store.proxy_usage().unwrap_or_default();
        Ok(proxies
            .into_iter()
            .map(|p| {
                let used_by = usage.get(&p.id).cloned().unwrap_or_default();
                ProxyRow { proxy: p, used_by }
            })
            .collect())
    }

    pub async fn add_proxy(&self, input: &ProxyInput) -> Result<AddProxyResult, String> {
        let scheme = netproxy::normalize_scheme(&input.scheme)
            .ok_or_else(|| format!("unsupported scheme {:?}", input.scheme))?;
        let host = input.host.trim().to_string();
        if host.is_empty() || input.port <= 0 || input.port > 65535 {
            return Err("proxy host and port (1..65535) are required".into());
        }
        if let Ok(existing) = self.store.list_proxies()
            && let Some(dup) = existing.into_iter().find(|x| {
                x.scheme == scheme
                    && x.host.eq_ignore_ascii_case(&host)
                    && x.port == input.port
                    && x.username == input.username
            })
        {
            return Ok(AddProxyResult {
                proxy: dup,
                duplicate: true,
                check_error: String::new(),
            });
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
            expires_on: input.expires_on.clone(),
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
        let (proxy, check_error) = match self.check_proxy(&p.id).await {
            Ok(checked) => (checked, String::new()),
            Err(err) => (p, err),
        };
        Ok(AddProxyResult {
            proxy,
            duplicate: false,
            check_error,
        })
    }

    pub async fn check_proxy(&self, id: &str) -> Result<Proxy, String> {
        let mut px = self.store.get_proxy(id).map_err(|e| e.to_string())?;
        let pass = match self.secrets.get(SERVICE_PROXY, id) {
            Ok(b) => String::from_utf8(b).map_err(|e| format!("invalid proxy password utf8: {e}"))?,
            Err(storage_core::error::StorageError::SecretNotFound) => String::new(),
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

    pub fn import_proxies(&self, text: &str, label_prefix: &str) -> Result<ImportResult, String> {
        let parsed = netproxy::parse_list(text);
        let mut res = ImportResult::default();
        for item in parsed {
            if !item.err.is_empty() {
                res.errors.push(item);
                continue;
            }
            let up = item.upstream;
            let mut p = Proxy {
                id: Self::random_id(),
                label: if label_prefix.is_empty() {
                    format!("{}:{}", up.host, up.port)
                } else {
                    format!("{label_prefix} #{}", res.added + 1)
                },
                scheme: up.scheme,
                host: up.host,
                port: up.port as i32,
                username: up.username,
                note: item.note,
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
                res.proxies.push(p);
            } else {
                res.skipped += 1;
            }
        }
        self.notify("proxies");
        Ok(res)
    }

    pub fn delete_proxy(&self, id: &str) -> Result<(), String> {
        self.store.delete_proxy(id).map_err(|e| e.to_string())?;
        let _ = self.secrets.delete(SERVICE_PROXY, id);
        self.notify("proxies");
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
        self.store
            .create_extension(&mut ext)
            .map_err(|e| e.to_string())?;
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
        let key = self
            .secrets
            .get(SERVICE_TOTP, &acc.secret_key)
            .map_err(|e| e.to_string())?;
        let (code, remaining) = totp::code(&key, chrono::Utc::now().timestamp());
        Ok(TotpCode { code, remaining })
    }

    pub fn take_snapshot(&self, profile_id: &str, reason: &str) -> Result<Snapshot, String> {
        let key = self.snapshot_key()?;
        let src = self.dirs.profile(profile_id);
        let snap_dir = self.dirs.profile_snapshots(profile_id);
        fs::create_dir_all(&snap_dir).map_err(|e| e.to_string())?;
        let fname = format!("{}-{}.apsnap", chrono::Utc::now().format("%Y%m%d-%H%M%S"), Self::random_id());
        let dst = snap_dir.join(&fname);
        let f = fs::File::create(&dst).map_err(|e| e.to_string())?;
        let bytes = snapshot::write_dir(f, &src, &key, &|rel, _| {
            rel.contains("/Cache/") || rel.contains("/Code Cache/")
        })? as i64;
        let mut snap = Snapshot {
            id: 0,
            profile_id: profile_id.to_string(),
            created_at: String::new(),
            reason: reason.to_string(),
            bytes,
            file: fname,
        };
        self.store
            .add_snapshot(&mut snap)
            .map_err(|e| e.to_string())?;
        self.notify("snapshots");
        Ok(snap)
    }

    pub fn restore_snapshot(&self, snap_id: i64) -> Result<u64, String> {
        let snap = self
            .store
            .get_snapshot(snap_id)
            .map_err(|e| e.to_string())?;
        let key = self.snapshot_key()?;
        let path = self.dirs.profile_snapshots(&snap.profile_id).join(&snap.file);
        let raw = fs::read(&path).map_err(|e| e.to_string())?;
        let dst = self.dirs.profile(&snap.profile_id);
        fs::create_dir_all(&dst).map_err(|e| e.to_string())?;
        snapshot::restore_dir(Cursor::new(raw), &dst, &key)
    }

    fn snapshot_key(&self) -> Result<Vec<u8>, String> {
        if let Ok(k) = self.secrets.get(SERVICE_SNAPSHOT_KEY, "app")
            && k.len() == 32
        {
            return Ok(k);
        }
        let mut key = vec![0u8; 32];
        getrandom::getrandom(&mut key).map_err(|e| e.to_string())?;
        self.secrets
            .set(SERVICE_SNAPSHOT_KEY, "app", &key)
            .map_err(|e| e.to_string())?;
        Ok(key)
    }

    pub fn import_bookmarks(
        &self,
        profile_id: &str,
        folder: &str,
        html: &[u8],
    ) -> Result<usize, String> {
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
        })
    }

    // --- Mobile & APK Multi-Account (with Phase 1+2 Lords Mobile Optimizations) ---

    pub fn list_mobile_devices(&self, filter: &ProfileFilter) -> Result<Vec<MobileRow>, String> {
        let devices = self
            .store
            .list_mobile_devices(filter)
            .map_err(|e| e.to_string())?;
        let proxies: HashMap<String, Proxy> = self
            .store
            .list_proxies()
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.id.clone(), p))
            .collect();
        let running: HashMap<String, mobile_engine::types::MobileRun> = self
            .avo
            .running_devices()
            .into_iter()
            .map(|r| (r.device_id.clone(), r))
            .collect();

        Ok(devices
            .into_iter()
            .map(|d| {
                let run = running.get(&d.id);
                let px = proxies.get(&d.proxy_id);
                MobileRow {
                    state: run
                        .map(|r| r.state.clone())
                        .unwrap_or_else(|| "stopped".into()),
                    pid: run.map(|r| r.pid).unwrap_or(0),
                    adb_port: run.map(|r| r.adb_port).unwrap_or(0),
                    phase: run.map(|r| r.phase.clone()).unwrap_or_default(),
                    error: run.map(|r| r.error.clone()).unwrap_or_default(),
                    proxy_label: px.map(|x| x.label.clone()).unwrap_or_default(),
                    proxy_country: px.map(|x| x.country.clone()).unwrap_or_default(),
                    device: d,
                }
            })
            .collect())
    }

    pub fn create_mobile_device(&self, input: &MobileInput) -> Result<MobileDevice, String> {
        let mut d = MobileDevice {
            id: Self::random_id(),
            name: if input.name.trim().is_empty() {
                "Android Device".into()
            } else {
                input.name.trim().to_string()
            },
            driver: if input.driver.is_empty() {
                "avo".into()
            } else {
                input.driver.clone()
            },
            platform: "android".into(),
            proxy_id: input.proxy_id.clone(),
            ram_mb: if input.ram_mb > 0 { input.ram_mb } else { 3072 },
            cpus: if input.cpus > 0 { input.cpus } else { 2 },
            preset: if input.preset.is_empty() {
                "balanced".into()
            } else {
                input.preset.clone()
            },
            screen_w: if input.screen_w > 0 { input.screen_w } else { 780 },
            screen_h: if input.screen_h > 0 { input.screen_h } else { 1688 },
            density: if input.density > 0 { input.density } else { 320 },
            with_gms: input.with_gms,
            identity_json: input.identity_json.clone(),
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
            ..Default::default()
        }
    }

    pub fn clone_apk_to_mobile(
        &self,
        pkg: &str,
        base_name: &str,
        count: usize,
        with_gms: bool,
    ) -> Result<Vec<MobileDevice>, String> {
        let mut created = Vec::with_capacity(count);
        for i in 1..=count.max(1) {
            let name = if count <= 1 {
                base_name.to_string()
            } else {
                format!("{base_name} #{i}")
            };
            let mut dev = Self::apk_account_profile(pkg, &name, with_gms);
            self.store
                .create_mobile_device(&mut dev)
                .map_err(|e| e.to_string())?;
            created.push(dev);
        }
        self.notify("mobile");
        self.notify("apk");
        Ok(created)
    }

    pub fn list_apk_accounts(&self, pkg: &str) -> Result<Vec<ApkAccountRow>, String> {
        let rows = self.list_mobile_devices(&ProfileFilter::default())?;
        Ok(rows
            .into_iter()
            .filter(|r| !r.device.apk_package.is_empty() && (pkg.is_empty() || r.device.apk_package == pkg))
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

    pub async fn start_mobile_device(&self, id: &str) -> Result<MobileStart, String> {
        let dev_rec = self
            .store
            .get_mobile_device(id)
            .map_err(|e| e.to_string())?;
        let upstream = self.resolve_mobile_upstream(&dev_rec.proxy_id)?;

        let dev = Device::from(&dev_rec);
        let run = self.avo.start(&dev, upstream).await?;
        let _ = self.store.mark_mobile_opened(id);
        let _ = self.store.put_mobile_launch(&storage_core::store::MobileLaunch {
            device_id: dev_rec.id.clone(),
            pid: run.pid,
            pid_start_time: run.pid_start_time.clone(),
            adb_port: run.adb_port as i32,
            relay_port: run.relay_port as i32,
            started_at: String::new(),
        });

        // Apply Play Store background restriction for BOTH APK and AFK Mobile VMs while keeping GMS intact.
        if (!dev_rec.apk_package.is_empty() || dev_rec.preset == "afk")
            && let Some(adb) = self.avo.adb_for(id)
        {
            tokio::spawn(async move {
                if adb.wait_boot(Duration::from_secs(90)).await.is_ok() {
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
            });
        }

        self.notify("mobile");
        Ok(MobileStart {
            device_id: run.device_id,
            pid: run.pid,
            adb_port: run.adb_port,
            state: run.state,
        })
    }

    pub async fn stop_mobile_device(&self, id: &str) -> Result<(), String> {
        self.avo.stop(id).await?;
        let _ = self.store.delete_mobile_launch(id);
        self.notify("mobile");
        Ok(())
    }

    pub fn inspect_apk(&self, path: &Path) -> Result<apk::InspectResult, String> {
        apk::inspect_file(path)
    }

    pub fn add_apk(&self, input: &ApkInput) -> Result<MobileAPK, String> {
        let info = apk::inspect_file(Path::new(&input.file_path))?;
        if info.package.is_empty() {
            return Err("APK manifest has no package name".into());
        }
        let mut rec = MobileAPK {
            package: info.package,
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
            notes: input.notes.clone(),
            ..Default::default()
        };
        self.store
            .upsert_mobile_apk(&mut rec)
            .map_err(|e| e.to_string())?;
        self.notify("apk");
        Ok(rec)
    }

    pub fn mobile_availability(&self) -> MobileAvailability {
        match self.avo.runtime() {
            Some(rt) => MobileAvailability {
                supported: true,
                driver: "avo".into(),
                runtime_ready: true,
                image_ready: rt.image_dir.is_dir(),
                engine_version: rt.engine_version,
                reason: String::new(),
            },
            None => MobileAvailability {
                supported: cfg!(any(target_os = "macos", target_os = "windows")),
                driver: "avo".into(),
                runtime_ready: false,
                image_ready: false,
                engine_version: String::new(),
                reason: "AnyMobile runtime is not installed".into(),
            },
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
            proxy_id: self
                .store
                .get_setting("default_proxy")
                .unwrap_or_default(),
            on_open: self
                .store
                .get_setting(SETTING_ON_OPEN)
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "fresh".into()),
        }
    }

    pub fn set_defaults(&self, d: &Defaults) -> Result<(), String> {
        self.store
            .set_setting("default_engine", &d.engine)
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting("default_site", &d.site)
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting("default_proxy", &d.proxy_id)
            .map_err(|e| e.to_string())?;
        self.store
            .set_setting(SETTING_ON_OPEN, &d.on_open)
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
        let agent_manage = self.store.get_setting("api_agent_manage").unwrap_or_default() == "1";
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
                "api_agent_manage",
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
        if let Ok(b) = self.secrets.get(SERVICE_API_TOKEN, "local")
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
            .set(SERVICE_API_TOKEN, "local", tok.as_bytes())
            .map_err(|e| e.to_string())?;
        Ok(tok)
    }

    pub fn storage_info(&self) -> StorageInfo {
        let profiles_dir = self.dirs.profiles();
        let engines_dir = self.dirs.engines();
        let mobile_dir = self.dirs.mobile();
        let uploads_dir = self.dirs.uploads();

        let profiles_bytes = disk::unique_dir_size(&[profiles_dir.as_path()]);
        let engines_bytes = disk::unique_dir_size(&[engines_dir.as_path()]);
        let mobile_bytes = disk::unique_dir_size(&[mobile_dir.as_path()]);
        let snapshots_bytes = self.store.snapshot_bytes().unwrap_or(0);
        let uploads_bytes = disk::unique_dir_size(&[uploads_dir.as_path()]);
        let free_bytes = sys::free_bytes(&self.dirs.root).unwrap_or(0);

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
        let mut orphans = Vec::new();
        if let Ok(ents) = fs::read_dir(&profiles_dir) {
            for e in ents.flatten() {
                if let Some(name) = e.file_name().to_str()
                    && !known.contains(name)
                {
                    orphans.push(name.to_string());
                }
            }
        }
        let mut cache_bytes = 0i64;
        if let Ok(ents) = fs::read_dir(&profiles_dir) {
            for e in ents.flatten() {
                let p = e.path();
                for sub in ["Default/Cache", "Default/Code Cache", "Default/GPUCache", "ShaderCache"] {
                    let target = p.join(sub);
                    if target.exists() {
                        cache_bytes += disk::unique_dir_size(&[target.as_path()]);
                    }
                }
            }
        }
        StorageInfo {
            total_bytes: profiles_bytes + engines_bytes + mobile_bytes + snapshots_bytes + uploads_bytes,
            profiles_bytes,
            engines_bytes,
            mobile_bytes,
            snapshots_bytes,
            cache_bytes,
            uploads_bytes,
            free_bytes,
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

    pub fn update_status(&self) -> UpdateStatus {
        UpdateStatus {
            current: self.version.clone(),
            latest: self.version.clone(),
            available: false,
            auto: self.store.get_setting("update_auto").unwrap_or_default() != "0",
            notes: String::new(),
            checked_at: String::new(),
            error: String::new(),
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
        let raw = serde_json::to_string(ids).map_err(|e| e.to_string())?;
        self.store
            .set_setting(SETTING_PROFILE_ORDER, &raw)
            .map_err(|e| e.to_string())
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
