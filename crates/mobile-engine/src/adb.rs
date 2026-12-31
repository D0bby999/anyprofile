// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use futures_util::StreamExt;
use sha2::{Digest, Sha256};
use tokio::process::Command;
use zip::ZipArchive;

pub const BOOT_TIMEOUT: Duration = Duration::from_secs(if cfg!(windows) {
    600
} else if cfg!(target_os = "macos") {
    240
} else {
    90
});

pub const AURORA_PKG: &str = "com.aurora.store";
pub const AURORA_FILE: &str = "aurora-store-4.8.4.apk";
pub const AURORA_URL: &str = "https://f-droid.org/repo/com.aurora.store_76.apk";
pub const AURORA_SHA256: &str =
    "fd9c75d90d0f4a7c132b9b4a5a2cf1992a45e03b8d8ff988b7dcfbc0db2c4d11";
const AURORA_GRANT_SCRIPT: &str = "appops set com.aurora.store REQUEST_INSTALL_PACKAGES allow; \
     appops set com.aurora.store MANAGE_EXTERNAL_STORAGE allow; \
     appops set com.aurora.store SYSTEM_ALERT_WINDOW allow; \
     pm grant com.aurora.store android.permission.POST_NOTIFICATIONS";

#[derive(Debug, Clone)]
pub struct Adb {
    pub bin: PathBuf,
    pub serial: String,
    boot_probe: Arc<tokio::sync::Mutex<Option<tokio::time::Instant>>>,
    pub(crate) reader: Arc<tokio::sync::Mutex<crate::ui_reader::Reader>>,
    /// 0 = unprobed, 1 = direct shell v2 enabled, 2 = disabled (use CLI).
    direct_state: Arc<AtomicU8>,
}

fn adb_cmd(bin: &Path) -> Command {
    let mut cmd = Command::new(bin);
    // Kill child on timeout/drop so wedged adb commands never leak zombie processes.
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    {
        cmd.creation_flags(0x0800_0000);
    }
    cmd
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallOutcome {
    Installed,
    Unchanged,
}

impl Adb {
    pub fn new(bin: impl Into<PathBuf>, serial: impl Into<String>) -> Self {
        Self {
            bin: bin.into(),
            serial: serial.into(),
            boot_probe: Default::default(),
            reader: Default::default(),
            direct_state: Arc::new(AtomicU8::new(0)),
        }
    }

    pub fn for_port(bin: impl Into<PathBuf>, port: u16) -> Self {
        Self::new(bin, format!("127.0.0.1:{port}"))
    }

    pub async fn run(&self, args: &[&str], timeout: Duration) -> Result<Vec<u8>, String> {
        let mut full: Vec<&str> = Vec::with_capacity(args.len() + 2);
        if !self.serial.is_empty() {
            full.push("-s");
            full.push(&self.serial);
        }
        full.extend_from_slice(args);

        let child = adb_cmd(&self.bin)
            .args(&full)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("spawn adb: {e}"))?;

        let out = tokio::time::timeout(timeout, child.wait_with_output())
            .await
            .map_err(|_| format!("adb {:?}: timeout", args))?
            .map_err(|e| format!("adb {:?}: {e}", args))?;

        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            let msg = if err.trim().is_empty() {
                String::from_utf8_lossy(&out.stdout).trim().to_string()
            } else {
                err.trim().to_string()
            };
            return Err(format!("adb {:?}: {msg}", args));
        }
        Ok(out.stdout)
    }

    pub async fn connect(&self) -> Result<(), String> {
        let mut cmd = adb_cmd(&self.bin);
        cmd.args(["connect", &self.serial])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = tokio::time::timeout(Duration::from_secs(5), cmd.status()).await;
        Ok(())
    }

    pub async fn disconnect(&self) {
        let mut cmd = adb_cmd(&self.bin);
        cmd.args(["disconnect", &self.serial])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let _ = tokio::time::timeout(Duration::from_secs(5), cmd.status()).await;
    }

    async fn try_direct_port(&self) -> Option<u16> {
        let port = crate::adb_proto::local_adb_port()?;
        if !crate::adb_proto::valid_direct_serial(&self.serial) {
            return None;
        }
        // Only enable direct socket for real adb binaries, never fake/mock scripts in unit tests.
        let bin_name = self
            .bin
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if bin_name != "adb" && bin_name != "adb.exe" {
            return None;
        }
        // Also skip when serial doesn't look like a local/TCP or emulator device on port 5037.
        match self.direct_state.load(Ordering::Acquire) {
            1 => return Some(port),
            2 => return None,
            _ => {}
        }
        // One read-only probe confirms the local ADB daemon supports shell,v2,raw for this serial.
        match crate::adb_proto::run_shell_v2(port, &self.serial, "true", Duration::from_secs(2))
            .await
        {
            crate::adb_proto::DirectOutcome::Completed(Ok(_)) => {
                self.direct_state.store(1, Ordering::Release);
                Some(port)
            }
            _ => {
                self.direct_state.store(2, Ordering::Release);
                None
            }
        }
    }

    pub async fn shell(&self, cmd: &str, timeout: Duration) -> Result<String, String> {
        if let Some(port) = self.try_direct_port().await {
            let start = tokio::time::Instant::now();
            match crate::adb_proto::run_shell_v2(port, &self.serial, cmd, timeout).await {
                crate::adb_proto::DirectOutcome::Completed(Ok(bytes)) => {
                    return Ok(String::from_utf8_lossy(&bytes).into_owned());
                }
                crate::adb_proto::DirectOutcome::Completed(Err(e)) => {
                    // Never replay an ambiguous or already-sent command via CLI.
                    return Err(e);
                }
                crate::adb_proto::DirectOutcome::ConnectFailed => {
                    let rem = timeout.saturating_sub(start.elapsed());
                    if rem.is_zero() {
                        return Err("adb shell: timeout".into());
                    }
                    let bytes = self.run(&["shell", cmd], rem).await?;
                    return Ok(String::from_utf8_lossy(&bytes).into_owned());
                }
            }
        }
        let bytes = self.run(&["shell", cmd], timeout).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn push(&self, local: &Path, remote: &str) -> Result<(), String> {
        let local_s = local.to_string_lossy();
        self.run(&["push", &local_s, remote], Duration::from_secs(120))
            .await?;
        Ok(())
    }

    pub async fn pull(&self, remote: &str, local: &Path) -> Result<(), String> {
        let local_s = local.to_string_lossy();
        self.run(&["pull", remote, &local_s], Duration::from_secs(120))
            .await?;
        Ok(())
    }

    pub async fn install(&self, apk: &Path) -> Result<(), String> {
        let s = apk.to_string_lossy();
        self.run(&["install", "-r", "-g", &s], Duration::from_secs(180))
            .await?;
        Ok(())
    }

    pub async fn install_multiple(&self, apks: &[PathBuf]) -> Result<(), String> {
        if apks.is_empty() {
            return Err("no .apk files to install".into());
        }
        let owned: Vec<String> = apks
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect();
        let mut args: Vec<&str> = Vec::with_capacity(owned.len() + 3);
        args.push("install-multiple");
        args.push("-r");
        args.push("-g");
        for s in &owned {
            args.push(s.as_str());
        }
        self.run(&args, Duration::from_secs(240)).await?;
        Ok(())
    }

    /// Installs either a standalone `.apk` or a split bundle (`.xapk`, `.apks`, `.apkm`) with optional OBBs.
    pub async fn install_package(&self, path: &Path) -> Result<(), String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let is_bundle = matches!(ext.as_str(), "xapk" | "apks" | "apkm")
            || crate::apk::inspect_file(path)
                .map(|info| info.is_split_bundle)
                .unwrap_or(false);
        if !is_bundle {
            return self.install(path).await;
        }
        let src = path.to_path_buf();
        let extracted = tokio::task::spawn_blocking(move || extract_split_bundle(&src))
            .await
            .map_err(|e| format!("extract split bundle: {e}"))??;
        let res = async {
            self.install_multiple(&extracted.apks).await?;
            for obb in &extracted.obbs {
                let remote_dir = format!("/sdcard/Android/obb/{}", obb.package);
                let remote_file = format!("{remote_dir}/{}", obb.file_name);
                let _ = self
                    .shell(&format!("mkdir -p '{remote_dir}'"), Duration::from_secs(10))
                    .await;
                self.push(&obb.local_path, &remote_file).await?;
            }
            Ok(())
        }
        .await;
        let _ = fs::remove_dir_all(&extracted.tmp_dir);
        res
    }

    pub async fn install_package_dedup(
        &self,
        path: &Path,
        package_hint: Option<&str>,
    ) -> Result<InstallOutcome, String> {
        let ext = path
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        let pkg = package_hint
            .filter(|p| valid_android_pkg(p))
            .map(ToOwned::to_owned)
            .or_else(|| {
                crate::apk::inspect_file(path)
                    .ok()
                    .filter(|info| !info.is_split_bundle && valid_android_pkg(&info.package))
                    .map(|info| info.package)
            });
        // Single-APK SHA-256 skip: avoids redundant push + pm install when identical.
        if ext == "apk"
            && let Some(pkg_name) = pkg
            && let Ok(local_sha) = file_sha256_hex(path)
        {
            let check = format!(
                "p=$(pm path '{pkg_name}' | head -n 1) && test -n \"$p\" && sha256sum \"${{p#package:}}\""
            );
            if let Ok(out) = self.shell(&check, Duration::from_secs(6)).await
                && out
                    .split_whitespace()
                    .next()
                    .is_some_and(|h| h.eq_ignore_ascii_case(&local_sha))
            {
                return Ok(InstallOutcome::Unchanged);
            }
        }
        self.install_package(path).await?;
        Ok(InstallOutcome::Installed)
    }

    pub async fn install_aurora(&self, cache_dir: &Path) -> Result<(), String> {
        let apk = fetch_aurora_apk(cache_dir).await?;
        self.install(&apk).await?;
        let _ = self.shell(AURORA_GRANT_SCRIPT, Duration::from_secs(10)).await;
        let _ = self
            .shell(
                &format!("monkey -p {AURORA_PKG} -c android.intent.category.LAUNCHER 1"),
                Duration::from_secs(10),
            )
            .await;
        Ok(())
    }

    pub async fn uninstall(&self, pkg: &str) -> Result<(), String> {
        self.run(&["uninstall", pkg], Duration::from_secs(60))
            .await?;
        Ok(())
    }

    pub async fn screencap_png(&self) -> Result<Vec<u8>, String> {
        self.run(&["exec-out", "screencap", "-p"], Duration::from_secs(15))
            .await
    }

    pub async fn screencap_raw(&self) -> Result<crate::capture::RgbFrame, String> {
        let raw = self
            .run(&["exec-out", "screencap"], Duration::from_secs(15))
            .await?;
        crate::capture::parse_raw_screencap(&raw)
    }

    pub async fn reader_preview(
        &self,
        max_width: i32,
        prev_hash: Option<u64>,
    ) -> Option<crate::ui_reader::ReaderPreview> {
        self.reader
            .lock()
            .await
            .try_preview(self, max_width, prev_hash)
            .await
    }

    pub(crate) fn boot_probe_active(&self) -> bool {
        self.boot_probe.try_lock().is_err()
    }

    pub async fn wait_boot(&self, timeout: Duration) -> Result<(), String> {
        let requested = tokio::time::Instant::now();
        tokio::time::timeout(timeout, async {
            let mut ready = self.boot_probe.lock().await;
            // Only overlapping requests can reuse a success: Android may reboot later.
            if ready.is_some_and(|at| at >= requested) {
                return;
            }
            loop {
                let _ = self.connect().await;
                if let Ok(out) = self
                    .shell("getprop sys.boot_completed", Duration::from_secs(4))
                    .await
                    && out.trim() == "1"
                {
                    *ready = Some(tokio::time::Instant::now());
                    return;
                }
                tokio::time::sleep(Duration::from_millis(750)).await;
            }
        })
        .await
        .map_err(|_| "android boot timed out".into())
    }

    pub async fn list_usb_devices(bin: &Path) -> Result<Vec<String>, String> {
        let mut cmd = adb_cmd(bin);
        cmd.arg("devices").stdin(Stdio::null());
        let out = tokio::time::timeout(Duration::from_secs(5), cmd.output())
            .await
            .map_err(|_| "adb devices: timeout".to_string())?
            .map_err(|e| e.to_string())?;
        let text = String::from_utf8_lossy(&out.stdout);
        let mut serials = Vec::new();
        for line in text.lines().skip(1) {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() >= 2
                && parts[1] == "device"
                && !parts[0].starts_with("127.0.0.1:")
                && !parts[0].starts_with("emulator-")
            {
                serials.push(parts[0].to_string());
            }
        }
        Ok(serials)
    }
}

#[derive(Debug)]
struct ExtractedObb {
    package: String,
    file_name: String,
    local_path: PathBuf,
}

#[derive(Debug)]
struct ExtractedBundle {
    tmp_dir: PathBuf,
    apks: Vec<PathBuf>,
    obbs: Vec<ExtractedObb>,
}

fn valid_android_pkg(pkg: &str) -> bool {
    !pkg.is_empty()
        && pkg.contains('.')
        && pkg.len() <= 160
        && pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
}

fn parse_obb_entry(zip_name: &str) -> Option<(String, String)> {
    let cleaned = zip_name.replace('\\', "/");
    let cleaned = cleaned.trim_start_matches("./");
    let parts: Vec<&str> = cleaned.split('/').filter(|p| !p.is_empty()).collect();
    for (i, part) in parts.iter().enumerate() {
        if part.eq_ignore_ascii_case("obb") && i + 2 < parts.len() {
            let pkg = parts[i + 1];
            let file = parts[parts.len() - 1];
            if valid_android_pkg(pkg)
                && file.to_ascii_lowercase().ends_with(".obb")
                && !file.starts_with('.')
                && file
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
            {
                return Some((pkg.to_string(), file.to_string()));
            }
        }
    }
    None
}

fn extract_split_bundle(bundle: &Path) -> Result<ExtractedBundle, String> {
    let file = File::open(bundle).map_err(|e| format!("open {}: {e}", bundle.display()))?;
    let mut zr = ZipArchive::new(file).map_err(|e| format!("invalid split bundle: {e}"))?;
    let tmp_dir = std::env::temp_dir().join(format!(
        "anyprofile-splits-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    fs::create_dir_all(&tmp_dir).map_err(|e| format!("create temp dir: {e}"))?;

    let mut apks = Vec::new();
    let mut obbs = Vec::new();
    for i in 0..zr.len() {
        let Ok(mut entry) = zr.by_index(i) else {
            continue;
        };
        if entry.is_dir() {
            continue;
        }
        let name = entry.name().replace('\\', "/");
        if name.starts_with("__MACOSX/") || name.contains("..") {
            continue;
        }
        let base = name.rsplit('/').next().unwrap_or("");
        if base.is_empty() || base.starts_with('.') {
            continue;
        }
        let lower = base.to_ascii_lowercase();
        if lower.ends_with(".apk") {
            if apks.len() >= 64 {
                let _ = fs::remove_dir_all(&tmp_dir);
                return Err("split bundle contains too many .apk files (> 64)".into());
            }
            let out_path = tmp_dir.join(format!("{:02}-{base}", apks.len()));
            let mut out = File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            apks.push(out_path);
        } else if lower.ends_with(".obb")
            && let Some((pkg, file_name)) = parse_obb_entry(&name)
        {
            let out_path = tmp_dir.join(format!("obb-{}-{file_name}", obbs.len()));
            let mut out = File::create(&out_path).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
            obbs.push(ExtractedObb {
                package: pkg,
                file_name,
                local_path: out_path,
            });
        }
    }
    if apks.is_empty() {
        let _ = fs::remove_dir_all(&tmp_dir);
        return Err(format!("no .apk files found inside {}", bundle.display()));
    }
    apks.sort();
    Ok(ExtractedBundle {
        tmp_dir,
        apks,
        obbs,
    })
}

pub fn file_sha256_hex(path: &Path) -> Result<String, String> {
    let mut f = File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = Sha256::new();
    let mut buf = [0u8; 64 * 1024];
    loop {
        let n = f.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    Ok(hex)
}

pub async fn fetch_aurora_apk(cache_dir: &Path) -> Result<PathBuf, String> {
    fs::create_dir_all(cache_dir).map_err(|e| format!("create cache dir: {e}"))?;
    let dst = cache_dir.join(AURORA_FILE);
    if dst.exists()
        && file_sha256_hex(&dst)
            .map(|h| h.eq_ignore_ascii_case(AURORA_SHA256))
            .unwrap_or(false)
    {
        return Ok(dst);
    }

    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(180))
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    let resp = client
        .get(AURORA_URL)
        .send()
        .await
        .map_err(|e| format!("download Aurora Store: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("download Aurora Store: HTTP {}", resp.status()));
    }
    let part = cache_dir.join(format!("{AURORA_FILE}.part"));
    let mut out = File::create(&part).map_err(|e| format!("write {}: {e}", part.display()))?;
    let mut hasher = Sha256::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("download Aurora Store: {e}"))?;
        hasher.update(&bytes);
        out.write_all(&bytes)
            .map_err(|e| format!("write {}: {e}", part.display()))?;
    }
    out.flush().map_err(|e| e.to_string())?;
    drop(out);

    let mut hex = String::with_capacity(64);
    for b in hasher.finalize() {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    if !hex.eq_ignore_ascii_case(AURORA_SHA256) {
        let _ = fs::remove_file(&part);
        return Err(format!(
            "Aurora Store checksum mismatch: expected {AURORA_SHA256}, got {hex}"
        ));
    }
    fs::rename(&part, &dst).map_err(|e| format!("save Aurora Store APK: {e}"))?;
    Ok(dst)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    #[test]
    fn extract_split_bundle_handles_splits_obb_and_ignores_traversal() {
        let td = tempfile::tempdir().unwrap();
        let xapk = td.path().join("sample.xapk");
        {
            let f = File::create(&xapk).unwrap();
            let mut zw = zip::ZipWriter::new(f);
            let opt = SimpleFileOptions::default();
            zw.start_file("base.apk", opt).unwrap();
            zw.write_all(b"PK\x03\x04base").unwrap();
            zw.start_file("config.arm64_v8a.apk", opt).unwrap();
            zw.write_all(b"PK\x03\x04arm64").unwrap();
            zw.start_file("../evil.apk", opt).unwrap();
            zw.write_all(b"bad").unwrap();
            zw.start_file("__MACOSX/._base.apk", opt).unwrap();
            zw.write_all(b"mac").unwrap();
            zw.start_file("Android/obb/com.example.game/main.1.com.example.game.obb", opt)
                .unwrap();
            zw.write_all(b"obb-data").unwrap();
            zw.finish().unwrap();
        }
        let ex = extract_split_bundle(&xapk).unwrap();
        assert_eq!(ex.apks.len(), 2);
        assert_eq!(ex.obbs.len(), 1);
        assert_eq!(ex.obbs[0].package, "com.example.game");
        assert_eq!(ex.obbs[0].file_name, "main.1.com.example.game.obb");
        let _ = fs::remove_dir_all(&ex.tmp_dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn overlapping_boot_waiters_share_only_the_current_probe() {
        use std::os::unix::fs::PermissionsExt;
        let td = tempfile::tempdir().unwrap();
        let bin = td.path().join("adb");
        fs::write(&bin, "#!/bin/sh\necho called >> \"$0.calls\"\necho 1\n").unwrap();
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o700)).unwrap();
        let adb = Adb::for_port(&bin, 1234);
        let clone = adb.clone();
        let timeout = Duration::from_secs(3);
        let probe = adb.boot_probe.lock().await;
        assert!(clone.boot_probe_active());
        drop(probe);
        tokio::try_join!(adb.wait_boot(timeout), clone.wait_boot(timeout), adb.wait_boot(timeout)).unwrap();
        assert!(!clone.boot_probe_active());
        let calls = || fs::read_to_string(bin.with_extension("calls")).unwrap().lines().count();
        assert_eq!(calls(), 2);
        adb.wait_boot(timeout).await.unwrap();
        assert_eq!(calls(), 4);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn run_kills_child_process_on_timeout() {
        let td = tempfile::tempdir().unwrap();
        let pid_file = td.path().join("child.pid");
        let script = format!("echo $$ > {}; exec sleep 30", pid_file.display());
        let adb = Adb::new("/bin/sh", "");
        let err = adb
            .run(&["-c", &script], Duration::from_millis(120))
            .await
            .unwrap_err();
        assert!(err.contains("timeout"), "unexpected err: {err}");
        // Give the kernel a moment to reap the SIGKILLed child.
        tokio::time::sleep(Duration::from_millis(80)).await;
        let pid: i32 = fs::read_to_string(&pid_file)
            .unwrap()
            .trim()
            .parse()
            .unwrap();
        let alive = std::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        assert!(!alive, "timed-out child process {pid} leaked");
    }
}
