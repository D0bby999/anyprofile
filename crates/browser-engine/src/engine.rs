// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::UNIX_EPOCH;

use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use storage_core::Dirs;
use storage_core::store::{EngineMeta, Profile};
use xz2::read::XzDecoder;
use zip::ZipArchive;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Version {
    pub engine: String,
    pub version: String,
    pub chromium: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    #[serde(flatten)]
    pub version: Version,
    pub installed: bool,
    #[serde(default)]
    pub problem: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Release {
    pub engine: String,
    pub version: String,
    pub chromium: String,
    pub platform: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub date: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub notes: String,
    pub url: String,
    pub sha256: String,
    pub files: HashMap<String, String>,
    pub bin: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub team_id: String,
    #[serde(default)]
    pub catalogue: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub min_app: String,
}

pub type ProgressFn = Arc<dyn Fn(u64, u64) + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct Runtime {
    pub user_data_dir: PathBuf,
    pub relay_port: u16,
    pub cdp: bool,
    pub cdp_pipe: bool,
    pub cookie_key: Vec<u8>,
    pub start_urls: Vec<String>,
    pub fresh_start: bool,
    pub extensions: Vec<PathBuf>,
}

#[derive(Debug, Clone, Default)]
pub struct LaunchSpec {
    pub binary: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub env_unset: Vec<String>,
    pub pipes: Vec<Vec<u8>>,
    pub cdp_pipe: bool,
    pub warning: String,
}

#[derive(Debug, Clone, Default)]
pub struct Identity {
    pub persona_id: String,
    pub platform: String,
    pub meta: EngineMeta,
    pub seed_hex: String,
}

pub fn host_platform() -> &'static str {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    {
        "darwin-arm64"
    }
    #[cfg(all(target_os = "macos", target_arch = "x86_64"))]
    {
        "darwin-amd64"
    }
    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    {
        "windows-amd64"
    }
    #[cfg(all(target_os = "linux", target_arch = "x86_64"))]
    {
        "linux-amd64"
    }
    #[cfg(all(target_os = "linux", target_arch = "aarch64"))]
    {
        "linux-arm64"
    }
}

pub fn window_name(p: &Profile) -> String {
    if p.serial > 0 {
        format!("#{} {}", p.serial, p.name)
    } else {
        p.name.clone()
    }
}

pub fn newer_version(a: &str, b: &str) -> bool {
    let pa: Vec<u32> = a.split('.').map(|s| s.parse().unwrap_or(0)).collect();
    let pb: Vec<u32> = b.split('.').map(|s| s.parse().unwrap_or(0)).collect();
    let n = pa.len().max(pb.len());
    for i in 0..n {
        let x = *pa.get(i).unwrap_or(&0);
        let y = *pb.get(i).unwrap_or(&0);
        if x != y {
            return x > y;
        }
    }
    false
}

pub struct Catalog {
    app: String,
    builtin: Vec<Release>,
    listed: RwLock<Vec<Release>>,
}

impl Catalog {
    pub fn new(app: impl Into<String>, builtin: Vec<Release>) -> Self {
        Self {
            app: app.into(),
            builtin,
            listed: RwLock::new(Vec::new()),
        }
    }

    pub fn set_listed(&self, releases: Vec<Release>) {
        *self.listed.write().unwrap() = releases;
    }

    pub fn for_engine(&self, engine_id: &str) -> Vec<Release> {
        let listed = self.listed.read().unwrap().clone();
        let mut seen = HashSet::new();
        let mut out = Vec::new();
        for r in self.builtin.iter().cloned().chain(listed) {
            if r.engine != engine_id || r.platform != host_platform() || !seen.insert(r.version.clone())
            {
                continue;
            }
            if !self.app.is_empty() && !r.min_app.is_empty() && newer_version(&r.min_app, &self.app) {
                continue;
            }
            out.push(r);
        }
        out.sort_by(|a, b| {
            if newer_version(&a.version, &b.version) {
                std::cmp::Ordering::Less
            } else if newer_version(&b.version, &a.version) {
                std::cmp::Ordering::Greater
            } else {
                std::cmp::Ordering::Equal
            }
        });
        out
    }

    pub fn find(&self, engine_id: &str, version: &str) -> Option<Release> {
        self.for_engine(engine_id)
            .into_iter()
            .find(|r| r.version == version)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stamp {
    size: u64,
    mod_nano: u128,
    sha256: String,
}

const STAMP_NAME: &str = ".verified.json";

pub fn verify_sha256(path: &Path, expected: &str) -> Result<(), String> {
    let mut f = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut h = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        h.update(&buf[..n]);
    }
    let got = hex::encode(h.finalize());
    if got != expected {
        return Err(format!("sha256 mismatch on {}: got {got}, want {expected}", path.display()));
    }
    Ok(())
}

pub fn check_installed(r: &Release, dir: &Path) -> Status {
    let mut st = Status {
        version: Version {
            engine: r.engine.clone(),
            version: r.version.clone(),
            chromium: r.chromium.clone(),
        },
        installed: false,
        problem: String::new(),
    };
    if !dir.join(&r.bin).exists() {
        return st;
    }
    let mut stamps: HashMap<String, Stamp> = fs::read(dir.join(STAMP_NAME))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut changed = false;
    for (rel, sum) in &r.files {
        let full = dir.join(rel);
        let Ok(meta) = fs::metadata(&full) else {
            st.problem = "engine files are missing; reinstall".into();
            return st;
        };
        let mod_nano = meta
            .modified()
            .ok()
            .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        if let Some(s) = stamps.get(rel)
            && s.sha256 == *sum
            && s.size == meta.len()
            && s.mod_nano == mod_nano
        {
            continue;
        }
        if verify_sha256(&full, sum).is_err() {
            st.problem = "engine files do not match the release; reinstall".into();
            return st;
        }
        stamps.insert(
            rel.clone(),
            Stamp {
                size: meta.len(),
                mod_nano,
                sha256: sum.clone(),
            },
        );
        changed = true;
    }
    if changed
        && let Ok(b) = serde_json::to_vec(&stamps)
        && let Err(e) = fs::write(dir.join(STAMP_NAME), b)
    {
        st.problem = e.to_string();
        return st;
    }
    st.installed = true;
    st
}

pub async fn download_file(
    url: &str,
    dest: &Path,
    progress: Option<ProgressFn>,
) -> Result<(), String> {
    let resp = reqwest::get(url).await.map_err(|e| e.to_string())?;
    if !resp.status().is_success() {
        return Err(format!("download {url}: {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    let mut out = File::create(dest).map_err(|e| e.to_string())?;
    let mut done = 0u64;
    let mut resp = resp;
    while let Some(chunk) = resp.chunk().await.map_err(|e| e.to_string())? {
        out.write_all(&chunk).map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        if let Some(ref cb) = progress {
            cb(done, total);
        }
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(())
}

pub fn extract_zip(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let f = File::open(archive).map_err(|e| e.to_string())?;
    let mut zr = ZipArchive::new(f).map_err(|e| e.to_string())?;
    for i in 0..zr.len() {
        let mut entry = zr.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = safe_rel(entry.name()) else {
            return Err(format!("unsafe zip path: {}", entry.name()));
        };
        let target = dest.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&target).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = File::create(&target).map_err(|e| e.to_string())?;
        io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&target, fs::Permissions::from_mode(mode));
        }
    }
    Ok(())
}

pub fn extract_tar_xz(archive: &Path, dest: &Path) -> Result<(), String> {
    fs::create_dir_all(dest).map_err(|e| e.to_string())?;
    let f = File::open(archive).map_err(|e| e.to_string())?;
    let xz = XzDecoder::new(f);
    let mut ar = tar::Archive::new(xz);
    ar.unpack(dest).map_err(|e| e.to_string())
}

fn safe_rel(s: &str) -> Option<PathBuf> {
    let mut out = PathBuf::new();
    for c in Path::new(&s.replace('\\', "/")).components() {
        match c {
            Component::Normal(p) => out.push(p),
            Component::CurDir => {}
            _ => return None,
        }
    }
    if out.as_os_str().is_empty() {
        None
    } else {
        Some(out)
    }
}

pub fn edit_prefs(path: &Path, edit: impl FnOnce(&mut Map<String, Value>) -> bool) -> Result<(), String> {
    let mut map: Map<String, Value> = match fs::read(path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("read {}: {e}", path.display()))?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            Map::new()
        }
        Err(e) => return Err(e.to_string()),
    };
    if !edit(&mut map) {
        return Ok(());
    }
    let out = serde_json::to_vec(&map).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("anyprofile-tmp");
    fs::write(&tmp, out).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).map_err(|e| e.to_string())
}

pub fn prefs_dict<'a>(m: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    if !m.get(key).is_some_and(Value::is_object) {
        m.insert(key.to_string(), Value::Object(Map::new()));
    }
    m.get_mut(key).and_then(Value::as_object_mut).unwrap()
}

pub fn stay_out_of_chrome_signin(m: &mut Map<String, Value>) -> bool {
    let signin = prefs_dict(m, "signin");
    let mut changed = false;
    for k in ["allowed", "allowed_on_next_startup"] {
        if signin.get(k).and_then(Value::as_bool) != Some(false) {
            signin.insert(k.to_string(), Value::Bool(false));
            changed = true;
        }
    }
    changed
}

#[async_trait]
pub trait BrowserEngine: Send + Sync {
    fn id(&self) -> &str;
    fn releases(&self) -> Vec<Release>;
    fn status(&self, version: &str) -> Status;
    async fn install(&self, version: &str, progress: Option<ProgressFn>) -> Result<(), String>;
    fn remove(&self, version: &str) -> Result<(), String>;
    fn new_identity(&self, roll: u64) -> Result<Identity, String>;
    fn uses_cookie_key(&self) -> bool;
    fn probe_sees_primary_lang_only(&self) -> bool {
        false
    }
    fn prepare_profile(&self, p: &Profile, rt: &Runtime) -> Result<(), String>;
    fn build_launch(&self, p: &Profile, rt: &Runtime) -> Result<LaunchSpec, String>;
}

pub struct AnyBrowserEngine {
    dirs: Dirs,
    cat: Catalog,
    mock_keychain: bool,
}

impl AnyBrowserEngine {
    pub fn new(dirs: Dirs) -> Self {
        Self {
            dirs,
            cat: Catalog::new("", anybrowser_builtin_releases()),
            mock_keychain: false,
        }
    }

    fn dir(&self, version: &str) -> PathBuf {
        self.dirs.engine("anybrowser", version)
    }

    fn resolve_release(&self, version: &str) -> Result<Release, String> {
        if version.is_empty() {
            return self
                .cat
                .for_engine("anybrowser")
                .into_iter()
                .next()
                .ok_or_else(|| "no anybrowser release for this platform".into());
        }
        self.cat
            .find("anybrowser", version)
            .ok_or_else(|| format!("unknown engine version: {version}"))
    }
}

pub fn anybrowser_builtin_releases() -> Vec<Release> {
    let mut files_159 = HashMap::new();
    files_159.insert(
        "anybrowser-159.0.8154.34-macos-arm64/Chromium.app/Contents/MacOS/Chromium".into(),
        "2a0f401f171df73a0597cf5a63747d75eeba7fc1b596782af1666748e33e0793".into(),
    );
    files_159.insert(
        "anybrowser-159.0.8154.34-macos-arm64/Chromium.app/Contents/Frameworks/Chromium Framework.framework/Versions/159.0.8154.34/Chromium Framework".into(),
        "18ee47b3fdd01efccda6983a0ca5904be885b011e3140cb386824190cf0091d5".into(),
    );
    let url = std::env::var("ANYPROFILE_ANYBROWSER_URL")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| {
            "https://github.com/D0bby999/anyprofile/releases/download/engine-anybrowser-0.5.1.159/anybrowser-159.0.8154.34-macos-arm64.zip".into()
        });
    vec![Release {
        engine: "anybrowser".into(),
        version: "0.5.1.159".into(),
        chromium: "159.0.8154.34".into(),
        platform: "darwin-arm64".into(),
        date: "2026-11-25".into(),
        notes: String::new(),
        url,
        sha256: "46631f041e9646236e951c556423f9c80fea9e5bbc03320aba82605e8d5f6eb4".into(),
        files: files_159,
        bin: "anybrowser-159.0.8154.34-macos-arm64/Chromium.app/Contents/MacOS/Chromium".into(),
        app: "anybrowser-159.0.8154.34-macos-arm64/Chromium.app".into(),
        team_id: "25C8SNXS6Q".into(),
        catalogue: String::new(),
        min_app: String::new(),
    }]
}

#[async_trait]
impl BrowserEngine for AnyBrowserEngine {
    fn id(&self) -> &str {
        "anybrowser"
    }

    fn releases(&self) -> Vec<Release> {
        self.cat.for_engine("anybrowser")
    }

    fn status(&self, version: &str) -> Status {
        let Ok(r) = self.resolve_release(version) else {
            return Status {
                version: Version {
                    engine: "anybrowser".into(),
                    version: version.into(),
                    chromium: String::new(),
                },
                installed: false,
                problem: "unknown engine version".into(),
            };
        };
        check_installed(&r, &self.dir(&r.version))
    }

    async fn install(&self, version: &str, progress: Option<ProgressFn>) -> Result<(), String> {
        let r = self.resolve_release(version)?;
        let dir = self.dir(&r.version);
        let parent = dir.parent().ok_or("invalid engine dir")?;
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        let staging = parent.join(format!(".staging-{}", r.version));
        let _ = fs::remove_dir_all(&staging);
        fs::create_dir_all(&staging).map_err(|e| e.to_string())?;

        let fname = r.url.rsplit('/').next().unwrap_or("engine.zip");
        let archive = staging.join(fname);
        download_file(&r.url, &archive, progress).await?;
        verify_sha256(&archive, &r.sha256)?;
        let tree = staging.join("tree");
        if r.url.ends_with(".tar.xz") {
            extract_tar_xz(&archive, &tree)?;
        } else {
            extract_zip(&archive, &tree)?;
        }
        let _ = fs::remove_file(&archive);
        for (rel, sum) in &r.files {
            verify_sha256(&tree.join(rel), sum)?;
        }
        if dir.exists() {
            fs::remove_dir_all(&dir).map_err(|e| e.to_string())?;
        }
        fs::rename(&tree, &dir).map_err(|e| e.to_string())?;
        let _ = fs::remove_dir_all(&staging);
        Ok(())
    }

    fn remove(&self, version: &str) -> Result<(), String> {
        let dir = self.dir(version);
        if dir.exists() {
            fs::remove_dir_all(dir).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    fn new_identity(&self, roll: u64) -> Result<Identity, String> {
        let mut seed = [0u8; 8];
        if roll == 0 {
            getrandom::getrandom(&mut seed).map_err(|e| e.to_string())?;
        } else {
            seed = roll.to_be_bytes();
        }
        let platform = if cfg!(windows) { "windows" } else { "macos" };
        Ok(Identity {
            persona_id: format!("anybrowser-{platform}"),
            platform: platform.into(),
            meta: EngineMeta::default(),
            seed_hex: hex::encode(seed),
        })
    }

    fn uses_cookie_key(&self) -> bool {
        false
    }

    fn probe_sees_primary_lang_only(&self) -> bool {
        true
    }

    fn prepare_profile(&self, p: &Profile, rt: &Runtime) -> Result<(), String> {
        let allow_geo = p.lat.is_some() && p.lon.is_some();
        edit_prefs(&rt.user_data_dir.join("Default").join("Preferences"), |m| {
            let signin = stay_out_of_chrome_signin(m);
            let prof = prefs_dict(m, "profile");
            let vals = prefs_dict(prof, "default_content_setting_values");
            let want = if allow_geo { 1 } else { 2 };
            let geo_changed = vals.get("geolocation").and_then(Value::as_i64) != Some(want);
            if geo_changed {
                vals.insert("geolocation".into(), Value::Number(want.into()));
            }
            signin || geo_changed
        })
    }

    fn build_launch(&self, p: &Profile, rt: &Runtime) -> Result<LaunchSpec, String> {
        if p.seed_hex.len() != 16 || !p.seed_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(format!("profile {} has an invalid seed", p.id));
        }
        let host_os = if cfg!(windows) { "windows" } else { "macos" };
        if !p.platform.is_empty() && p.platform != host_os {
            return Err(format!(
                "this profile opens only on the operating system it was created on: {}",
                p.platform
            ));
        }
        let r = self.resolve_release(&p.engine_version)?;
        let mut args = vec![
            format!("--user-data-dir={}", rt.user_data_dir.display()),
            "--no-default-browser-check".into(),
            "--no-first-run".into(),
        ];
        if !rt.fresh_start {
            args.push("--restore-last-session".into());
        }
        args.extend([
            "--disable-background-networking".into(),
            "--disable-domain-reliability".into(),
            "--disable-breakpad".into(),
            "--safebrowsing-disable-auto-update".into(),
            "--disable-field-trial-config".into(),
            "--disk-cache-size=20971520".into(),
            "--disable-backgrounding-occluded-windows".into(),
            "--disable-features=KeychainKeyProviderUserDataDirProtection".into(),
            format!("--window-name={}", window_name(p)),
            format!("--fingerprint={}", p.seed_hex),
            format!("--fingerprint-platform={host_os}"),
        ]);
        let mut env = Vec::new();
        if !p.timezone.is_empty() {
            args.push(format!("--fingerprint-timezone={}", p.timezone));
            env.push(("TZ".into(), p.timezone.clone()));
        }
        if !p.languages.is_empty() {
            args.push(format!("--fingerprint-locale={}", p.languages));
        }
        if p.engine_meta.hwc > 0 {
            args.push(format!("--fingerprint-hardware-concurrency={}", p.engine_meta.hwc));
        }
        if p.engine_meta.mem_gib > 0 {
            args.push(format!("--fingerprint-device-memory={}", p.engine_meta.mem_gib));
        }
        if rt.relay_port > 0 {
            args.extend([
                format!("--proxy-server=http://127.0.0.1:{}", rt.relay_port),
                "--proxy-bypass-list=<-loopback>".into(),
                "--disable-quic".into(),
                "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".into(),
                "--fingerprint-webrtc-udp=block".into(),
            ]);
        }
        if let (Some(lat), Some(lon)) = (p.lat, p.lon) {
            args.push(format!("--fingerprint-geolocation={lat:.6},{lon:.6}"));
        }
        if p.engine_meta.canvas_noise {
            args.push("--fingerprint-noise".into());
        }
        if self.mock_keychain {
            args.push("--use-mock-keychain".into());
        }
        if rt.cdp {
            args.push("--remote-debugging-port=0".into());
        }
        if rt.cdp_pipe {
            args.push("--remote-debugging-pipe".into());
        }
        if !rt.extensions.is_empty() {
            let joined = rt
                .extensions
                .iter()
                .map(|e| e.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join(",");
            args.push(format!("--load-extension={joined}"));
        }
        args.extend(rt.start_urls.iter().cloned());

        Ok(LaunchSpec {
            binary: self.dir(&r.version).join(&r.bin),
            args,
            env,
            env_unset: vec![
                "GOOGLE_API_KEY".into(),
                "GOOGLE_DEFAULT_CLIENT_ID".into(),
                "GOOGLE_DEFAULT_CLIENT_SECRET".into(),
            ],
            pipes: Vec::new(),
            cdp_pipe: rt.cdp_pipe,
            warning: String::new(),
        })
    }
}
