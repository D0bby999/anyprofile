// SPDX-License-Identifier: AGPL-3.0-or-later

//! AVO (Cuttlefish + Hypervisor.framework / WHPX) Android VM driver,
//! including all Phase 1+2 Lords Mobile multi-VM optimizations:
//! - Per-VM AFK/APK & 3+ VM FPS limits (30/5/1) + broadcastFPS on open/close/stop
//! - Automatic Focus Audio under >= 3 VMs or non-normal perf mode
//! - Auto-Balloon RAM Governor (15s tick, 45s warmup, 256 MiB steps, instant deflate on focus & on drop <2)
//! - 30 Hz EDID (--refresh-rate 30) & camera omission on AFK/APK VMs
//! - dalvik.vm.dex2oat64.enabled=true on A12.1 + bg-dexopt skip + blur disable + silent logcat tags

use std::collections::{BTreeMap, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use browser_engine::netproxy::Upstream;
use futures_util::StreamExt;
use futures_util::future::join_all;
use native_bridge::{fs_cow, process, sys, window};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use storage_core::Dirs;
#[cfg(unix)]
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpListener;
#[cfg(unix)]
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::watch;

use crate::adb::Adb;
use crate::types::{
    Device, MobileRun, ViewBadge, ViewInputEvent, mac_for, parse_identity, screen_of,
    valid_prop_value,
};
use crate::vnet::{Vnet, VnetConfig, VnetDialer};

pub const BALLOON_TICK: Duration = Duration::from_secs(15);
pub const BALLOON_WARMUP: Duration = Duration::from_secs(45);
pub const BALLOON_GUEST_FLOOR_MIB: i32 = 2048;
pub const BALLOON_MAX_RECLAIM_MIB: i32 = 1024;
pub const BALLOON_STEP_MIB: i32 = 256;
pub const BALLOON_HOST_LOW_AVAIL_MIB: i64 = 4096;
pub const BALLOON_HOST_TIGHT_MIB: i64 = 2048;

const ANYHOME_APK: &[u8] = include_bytes!("../embed/anyhome.apk");
const ANYHOME_PKG: &str = "com.anyprofile.home";
const ANYHOME_VERSION_CODE: u32 = 3;

pub fn desired_balloon_mib(
    ram_mb: i32,
    current_mib: i32,
    running_vms: usize,
    host_avail_mib: i64,
    is_focused: bool,
    warmed_up: bool,
) -> i32 {
    if is_focused || !warmed_up || running_vms < 2 {
        return 0;
    }
    let cap = (ram_mb - BALLOON_GUEST_FLOOR_MIB).min(BALLOON_MAX_RECLAIM_MIB);
    if cap <= 0 {
        return 0;
    }
    if host_avail_mib >= BALLOON_HOST_LOW_AVAIL_MIB {
        return (current_mib - BALLOON_STEP_MIB).max(0);
    }
    let limit = if host_avail_mib >= BALLOON_HOST_TIGHT_MIB && running_vms < 4 {
        cap.min(512)
    } else {
        cap
    };
    if current_mib < limit {
        (current_mib + BALLOON_STEP_MIB).min(limit)
    } else {
        limit
    }
}

#[derive(Debug, Clone, Default)]
pub struct AvoRuntime {
    pub root: PathBuf,
    pub vmm_bin: PathBuf,
    pub adb_bin: PathBuf,
    pub view_bin: PathBuf,
    pub gfxstream_dir: PathBuf,
    pub layers_dir: PathBuf,
    pub image_dir: PathBuf,
    pub image_version: String,
    pub profiles_dir: PathBuf,
    pub engine_version: String,
}

impl AvoRuntime {
    pub fn discover(dirs: &Dirs) -> Option<Self> {
        let root = std::env::var("ANYPROFILE_AVO_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| dirs.mobile().join("avo"));
        let vmm_name = if cfg!(windows) {
            "anyprofile-vmm.exe"
        } else {
            "anyprofile-vmm"
        };
        let eng_root = if root.join("engine").join("bin").join(vmm_name).exists() {
            root.join("engine")
        } else {
            root.clone()
        };
        let vmm_bin = eng_root.join("bin").join(vmm_name);
        if !vmm_bin.exists() {
            return None;
        }
        let adb_name = if cfg!(windows) { "adb.exe" } else { "adb" };
        let adb_bin = [
            eng_root.join("bin").join(adb_name),
            root.join("bin").join(adb_name),
            PathBuf::from(adb_name),
        ]
        .into_iter()
        .find(|p| p.exists() || p == Path::new(adb_name))
        .unwrap_or_else(|| PathBuf::from(adb_name));
        let view_bin = resolve_view_binary(&eng_root);
        let engine_version = fs::read_to_string(eng_root.join("VERSION"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();

        // Match legacy layout: <avoRoot>/image/current -> <avoRoot>/image/<ver>
        let image_version = fs::read_to_string(root.join("image").join("current"))
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let image_dir = if !image_version.is_empty()
            && !image_version.contains(['/', '\\'])
            && image_version != "."
            && image_version != ".."
        {
            root.join("image").join(&image_version)
        } else {
            root.join("image")
        };

        Some(Self {
            gfxstream_dir: eng_root.join("gfxstream"),
            layers_dir: eng_root.join("layers"),
            profiles_dir: eng_root.join("profiles"),
            image_dir,
            image_version,
            root,
            vmm_bin,
            adb_bin,
            view_bin,
            engine_version,
        })
    }
}

fn resolve_view_binary(eng_root: &Path) -> PathBuf {
    let view_name = if cfg!(windows) {
        "anyprofile-view.exe"
    } else {
        "anyprofile-view"
    };
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        for rel in [
            "../Resources/anyprofile-view",
            view_name,
            "anyprofile-view-win.exe",
        ] {
            let p = dir.join(rel);
            if p.exists() {
                return p;
            }
        }
    }
    let fallback = eng_root.join("bin").join(view_name);
    if fallback.exists() {
        return fallback;
    }
    PathBuf::from("build/anyprofile-view")
}

#[derive(Debug, Clone, Default)]
pub struct LaunchSpec {
    pub properties_text: String,
    pub fingerprint: String,
    pub hardware: String,
    pub cpu_clusters: String,
}

pub fn build_launch_spec(d: &Device, is_a12: bool) -> LaunchSpec {
    let mut props: BTreeMap<String, String> = BTreeMap::new();
    let mut set_prop = |k: &str, v: &str| {
        if !k.is_empty() && valid_prop_value(v) {
            props.insert(k.to_string(), v.to_string());
        }
    };

    let mut spec = LaunchSpec::default();
    if let Some(id) = parse_identity(&d.identity_json) {
        set_prop("ro.product.model", &id.model);
        set_prop("ro.product.brand", &id.brand);
        set_prop("ro.product.manufacturer", &id.manufacturer);
        set_prop("ro.product.device", &id.device);
        set_prop("ro.product.name", &id.product);
        set_prop("ro.product.board", &id.board);
        set_prop("ro.board.platform", &id.platform);
        set_prop("ro.build.fingerprint", &id.fingerprint);
        set_prop("ro.build.id", &id.build_id);
        set_prop("ro.build.version.incremental", &id.incremental);
        set_prop("ro.serialno", &id.serial);
        set_prop("ro.boot.serialno", &id.serial);
        if !id.fingerprint.is_empty() {
            spec.fingerprint = id.fingerprint;
        }
        if !id.hardware.is_empty() {
            spec.hardware = id.hardware;
        }
    }
    if !d.android_id.is_empty() && valid_prop_value(&d.android_id) {
        set_prop("persist.anyprofile.android_id", &d.android_id);
    }

    // No Bluetooth HCI controller is attached; prevent com.android.bluetooth crash dialogs.
    set_prop("config.disable_bluetooth", "true");
    // Android 12.1 image is arm64-only (no dex2oat32 binary); force dex2oat64 to eliminate 400+ installd errors.
    if is_a12 {
        set_prop("dalvik.vm.dex2oat64.enabled", "true");
    }
    if d.preset == "afk" || d.preset == "automation" || d.is_apk() {
        set_prop("pm.dexopt.bg-dexopt", "skip");
        set_prop("persist.sys.sf.disable_blurs", "1");
    }

    let mut text = String::new();
    for (k, v) in props {
        text.push_str(&k);
        text.push('=');
        text.push_str(&v);
        text.push('\n');
    }
    spec.properties_text = text;
    spec
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceMetrics {
    pub boot_ms: i64,
    pub start_ms: i64,
    pub reset_ms: i64,
    pub adb_port: u16,
    pub headless: bool,
    pub actions: i64,
    pub last_action_ms: i64,
    pub snapshot_ms: i64,
}

#[derive(Debug, Clone, Default)]
pub struct StartOptions {
    pub timezone: String,
    pub locale: String,
    pub country: String,
    pub lat: Option<f64>,
    pub lon: Option<f64>,
    pub badge: Option<ViewBadge>,
    pub headless: bool,
}

#[derive(Debug, Clone, Copy, Default, Serialize, Deserialize)]
struct SavedWindow {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    #[serde(default, rename = "onTop")]
    on_top: bool,
    #[serde(default)]
    unpinned: bool,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    minimized: bool,
    #[serde(default)]
    landscape: bool,
}

pub struct AdbBridge {
    pub port: u16,
    stop_tx: watch::Sender<bool>,
}

impl AdbBridge {
    #[cfg(unix)]
    pub async fn start(vsock_path: PathBuf) -> Result<Self, String> {
        let ln = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("adb bridge bind: {e}"))?;
        let port = ln.local_addr().map_err(|e| e.to_string())?.port();
        let (stop_tx, mut stop_rx) = watch::channel(false);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    res = ln.accept() => {
                        let Ok((mut client, _)) = res else { break };
                        let vs_path = vsock_path.clone();
                        tokio::spawn(async move {
                            let Ok(mut vs) = UnixStream::connect(&vs_path).await else { return };
                            if vs.write_all(b"CONNECT 5555\n").await.is_err() {
                                return;
                            }
                            let mut br = BufReader::new(vs);
                            let mut reply = String::new();
                            if br.read_line(&mut reply).await.is_err() || !reply.starts_with("OK ") {
                                return;
                            }
                            let mut vs_stream = br.into_inner();
                            let _ = tokio::io::copy_bidirectional(&mut client, &mut vs_stream).await;
                        });
                    }
                }
            }
        });

        Ok(Self { port, stop_tx })
    }

    #[cfg(windows)]
    pub async fn start(vsock_path: PathBuf) -> Result<Self, String> {
        let ln = TcpListener::bind("127.0.0.1:0")
            .await
            .map_err(|e| format!("adb bridge bind: {e}"))?;
        let port = ln.local_addr().map_err(|e| e.to_string())?.port();
        let (stop_tx, mut stop_rx) = watch::channel(false);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    res = ln.accept() => {
                        let Ok((client, _)) = res else { break };
                        let vs_path = vsock_path.clone();
                        tokio::spawn(async move {
                            let Ok(std_client) = client.into_std() else { return };
                            let _ = std_client.set_nonblocking(false);
                            let _ = tokio::task::spawn_blocking(move || {
                                use std::io::{BufRead, BufReader as StdBufReader, Read, Write};
                                let Ok(mut vs) = uds_windows::UnixStream::connect(&vs_path) else {
                                    return;
                                };
                                if vs.write_all(b"CONNECT 5555\n").is_err() {
                                    return;
                                }
                                let mut br = StdBufReader::new(vs);
                                let mut reply = String::new();
                                if br.read_line(&mut reply).is_err() || !reply.starts_with("OK ") {
                                    return;
                                }
                                let Ok(mut vs_r) = br.into_inner().try_clone() else { return };
                                let Ok(mut vs_w) = vs_r.try_clone() else { return };
                                let Ok(mut c_r) = std_client.try_clone() else { return };
                                let mut c_w = std_client;
                                let t1 = std::thread::spawn(move || {
                                    let _ = std::io::copy(&mut c_r, &mut vs_w);
                                    let _ = vs_w.shutdown(std::net::Shutdown::Write);
                                });
                                let mut buf = [0u8; 16 * 1024];
                                while let Ok(n) = vs_r.read(&mut buf) {
                                    if n == 0 || c_w.write_all(&buf[..n]).is_err() {
                                        break;
                                    }
                                }
                                let _ = c_w.shutdown(std::net::Shutdown::Write);
                                let _ = t1.join();
                            })
                            .await;
                        });
                    }
                }
            }
        });

        Ok(Self { port, stop_tx })
    }

    #[cfg(not(any(unix, windows)))]
    pub async fn start(_vsock_path: PathBuf) -> Result<Self, String> {
        Err("AVO vsock ADB bridge is not supported on this platform".into())
    }

    pub fn close(&self) {
        let _ = self.stop_tx.send(true);
    }
}

impl Drop for AdbBridge {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(unix)]
pub async fn send_control(sock_path: &Path, cmd: &str) -> Result<String, String> {
    let mut stream = tokio::time::timeout(Duration::from_secs(4), UnixStream::connect(sock_path))
        .await
        .map_err(|_| "control connect timeout".to_string())?
        .map_err(|e| format!("control connect: {e}"))?;
    let line_out = format!("{}\n", cmd.trim());
    stream
        .write_all(line_out.as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut br = BufReader::new(stream);
    let mut reply = String::new();
    tokio::time::timeout(Duration::from_secs(6), br.read_line(&mut reply))
        .await
        .map_err(|_| format!("control {cmd:?}: timeout"))?
        .map_err(|e| e.to_string())?;
    let trimmed = reply.trim().to_string();
    if trimmed == "ok" || trimmed.starts_with("ok ") {
        Ok(trimmed)
    } else if let Some(msg) = trimmed.strip_prefix("error ") {
        Err(msg.to_string())
    } else {
        Err(format!("control {cmd:?}: {trimmed}"))
    }
}

#[cfg(windows)]
pub async fn send_control(sock_path: &Path, cmd: &str) -> Result<String, String> {
    let path = sock_path.to_path_buf();
    let cmd_owned = cmd.to_string();
    tokio::time::timeout(
        Duration::from_secs(6),
        tokio::task::spawn_blocking(move || {
            use std::io::{BufRead, BufReader as StdBufReader, Write};
            let mut stream = uds_windows::UnixStream::connect(&path)
                .map_err(|e| format!("control connect: {e}"))?;
            let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
            let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));
            let line_out = format!("{}\n", cmd_owned.trim());
            stream
                .write_all(line_out.as_bytes())
                .map_err(|e| e.to_string())?;
            let mut br = StdBufReader::new(stream);
            let mut reply = String::new();
            br.read_line(&mut reply).map_err(|e| e.to_string())?;
            let trimmed = reply.trim().to_string();
            if trimmed == "ok" || trimmed.starts_with("ok ") {
                Ok(trimmed)
            } else if let Some(msg) = trimmed.strip_prefix("error ") {
                Err(msg.to_string())
            } else {
                Err(format!("control {cmd_owned:?}: {trimmed}"))
            }
        }),
    )
    .await
    .map_err(|_| format!("control {cmd:?}: timeout"))?
    .map_err(|e| format!("control task: {e}"))?
}

#[cfg(not(any(unix, windows)))]
pub async fn send_control(_sock_path: &Path, _cmd: &str) -> Result<String, String> {
    Err("AVO control socket is not supported on this platform".into())
}

// anyprofile-view exits immediately if control.sock is not listening yet.
const CONTROL_SOCKET_TIMEOUT: Duration = Duration::from_secs(if cfg!(windows) { 120 } else { 20 });

async fn wait_control_socket(
    sock_path: &Path,
    child: &mut std::process::Child,
    timeout: Duration,
) -> Result<(), String> {
    let deadline = Instant::now() + timeout;
    loop {
        if let Ok(Some(status)) = child.try_wait() {
            return Err(format!(
                "anyprofile-vmm exited before control socket was ready ({status})"
            ));
        }
        #[cfg(unix)]
        let ready = sock_path.exists() && UnixStream::connect(sock_path).await.is_ok();
        #[cfg(windows)]
        let ready = sock_path.exists() && uds_windows::UnixStream::connect(sock_path).is_ok();
        #[cfg(not(any(unix, windows)))]
        let ready = sock_path.exists();
        if ready {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(format!(
                "timed out waiting for anyprofile-vmm control socket after {timeout:?} (socket exists: {})",
                sock_path.exists()
            ));
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

#[derive(Debug, Clone, Deserialize)]
struct ViewEvent {
    #[serde(default)]
    ev: String,
    #[serde(default)]
    muted: bool,
    #[serde(default)]
    landscape: bool,
    #[serde(default)]
    x: i32,
    #[serde(default)]
    y: i32,
    #[serde(default)]
    w: i32,
    #[serde(default)]
    h: i32,
    #[serde(default)]
    phase: String,
    #[serde(default)]
    rx: f64,
    #[serde(default)]
    ry: f64,
    #[serde(default)]
    dy: f64,
    #[serde(default)]
    code: i32,
    #[serde(default)]
    down: bool,
    #[serde(default)]
    text: String,
}

struct ViewIpc {
    path: PathBuf,
    tx: tokio::sync::mpsc::UnboundedSender<String>,
    stop_tx: watch::Sender<bool>,
}

impl ViewIpc {
    #[cfg(unix)]
    fn start(
        path: PathBuf,
        on_connect: Arc<dyn Fn(&ViewIpc) + Send + Sync>,
        on_event: Arc<dyn Fn(ViewEvent) + Send + Sync>,
    ) -> Result<Arc<Self>, String> {
        let _ = fs::remove_file(&path);
        let ln = UnixListener::bind(&path).map_err(|e| format!("view ipc bind: {e}"))?;
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let ipc = Arc::new(Self {
            path,
            tx,
            stop_tx,
        });
        let ipc_weak = Arc::downgrade(&ipc);

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = stop_rx.changed() => break,
                    res = ln.accept() => {
                        let Ok((stream, _)) = res else { break };
                        if let Some(strong) = ipc_weak.upgrade() {
                            on_connect(&strong);
                        }
                        let (r, mut w) = stream.into_split();
                        let on_ev = Arc::clone(&on_event);
                        let mut read_task = tokio::spawn(async move {
                            let mut br = BufReader::new(r);
                            let mut line = String::new();
                            loop {
                                line.clear();
                                match br.read_line(&mut line).await {
                                    Ok(0) | Err(_) => break,
                                    Ok(_) => {
                                        if let Ok(ev) = serde_json::from_str::<ViewEvent>(&line)
                                            && !ev.ev.is_empty()
                                        {
                                            on_ev(ev);
                                        }
                                    }
                                }
                            }
                        });
                        loop {
                            tokio::select! {
                                _ = stop_rx.changed() => break,
                                _ = &mut read_task => break,
                                msg = rx.recv() => {
                                    let Some(line) = msg else { break };
                                    if w.write_all(line.as_bytes()).await.is_err() {
                                        break;
                                    }
                                }
                            }
                        }
                        read_task.abort();
                    }
                }
            }
        });

        Ok(ipc)
    }

    #[cfg(windows)]
    fn start(
        path: PathBuf,
        on_connect: Arc<dyn Fn(&ViewIpc) + Send + Sync>,
        on_event: Arc<dyn Fn(ViewEvent) + Send + Sync>,
    ) -> Result<Arc<Self>, String> {
        let _ = fs::remove_file(&path);
        let ln = uds_windows::UnixListener::bind(&path)
            .map_err(|e| format!("view ipc bind: {e}"))?;
        let _ = ln.set_nonblocking(true);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<String>();
        let (stop_tx, stop_rx) = watch::channel(false);
        let ipc = Arc::new(Self {
            path,
            tx,
            stop_tx,
        });
        let ipc_weak = Arc::downgrade(&ipc);
        let runtime = tokio::runtime::Handle::current();

        std::thread::Builder::new()
            .name("avo-view-ipc-win".into())
            .spawn(move || {
                use std::io::{BufRead, BufReader as StdBufReader, Write};
                loop {
                    if *stop_rx.borrow() {
                        break;
                    }
                    match ln.accept() {
                        Ok((stream, _)) => {
                            let _ = stream.set_nonblocking(false);
                            if let Some(strong) = ipc_weak.upgrade() {
                                on_connect(&strong);
                            }
                            let Ok(mut writer) = stream.try_clone() else { continue };
                            let on_ev = Arc::clone(&on_event);
                            let reader_done = Arc::new(std::sync::atomic::AtomicBool::new(false));
                            let rd_flag = Arc::clone(&reader_done);
                            let runtime = runtime.clone();
                            let r_thread = std::thread::spawn(move || {
                                let _entered = runtime.enter();
                                let mut br = StdBufReader::new(stream);
                                let mut line = String::new();
                                loop {
                                    line.clear();
                                    match br.read_line(&mut line) {
                                        Ok(0) | Err(_) => break,
                                        Ok(_) => {
                                            if let Ok(ev) = serde_json::from_str::<ViewEvent>(&line)
                                                && !ev.ev.is_empty()
                                            {
                                                on_ev(ev);
                                            }
                                        }
                                    }
                                }
                                rd_flag.store(true, std::sync::atomic::Ordering::SeqCst);
                            });
                            while !*stop_rx.borrow()
                                && !reader_done.load(std::sync::atomic::Ordering::SeqCst)
                            {
                                match rx.try_recv() {
                                    Ok(line) => {
                                        if writer.write_all(line.as_bytes()).is_err() {
                                            break;
                                        }
                                    }
                                    Err(tokio::sync::mpsc::error::TryRecvError::Empty) => {
                                        std::thread::sleep(Duration::from_millis(10));
                                    }
                                    Err(tokio::sync::mpsc::error::TryRecvError::Disconnected) => {
                                        break;
                                    }
                                }
                            }
                            let _ = writer.shutdown(std::net::Shutdown::Both);
                            let _ = r_thread.join();
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(25));
                        }
                        Err(_) => break,
                    }
                }
            })
            .map_err(|e| format!("spawn view ipc thread: {e}"))?;

        Ok(ipc)
    }

    #[cfg(not(any(unix, windows)))]
    fn start(
        _path: PathBuf,
        _on_connect: Arc<dyn Fn(&ViewIpc) + Send + Sync>,
        _on_event: Arc<dyn Fn(ViewEvent) + Send + Sync>,
    ) -> Result<Arc<Self>, String> {
        Err("AVO view IPC socket is not supported on this platform".into())
    }

    fn reveal(&self, pid: i32) -> bool {
        pid > 0 && process::alive(pid) && self.send_json(json!({"cmd": "set-visible", "visible": true}))
    }

    fn send_json(&self, val: serde_json::Value) -> bool {
        if let Ok(mut s) = serde_json::to_string(&val) {
            s.push('\n');
            return self.tx.send(s).is_ok();
        }
        false
    }

    fn close(&self) {
        let _ = self.stop_tx.send(true);
        let _ = fs::remove_file(&self.path);
    }
}

#[derive(Default)]
struct VolumeState {
    applied: Option<bool>,
    pending: Option<bool>,
}

impl VolumeState {
    fn request(&mut self, muted: bool) -> bool {
        if self.pending.or(self.applied) == Some(muted) {
            return false;
        }
        self.pending = Some(muted);
        true
    }

    fn complete(&mut self, muted: bool, success: bool) -> Option<bool> {
        self.applied = success.then_some(muted);
        if self.pending == Some(muted) {
            self.pending = None;
        }
        self.pending
    }
}

struct VmProc {
    _boot_lifetime: Option<tokio::sync::oneshot::Sender<()>>,
    device_id: String,
    volume: Arc<Mutex<VolumeState>>,
    pid: i32,
    pid_start_time: String,
    rt_dir: PathBuf,
    ctrl_sock: PathBuf,
    adb: Adb,
    adb_port: u16,
    bridge: Option<AdbBridge>,
    vnet: Option<Vnet>,
    ipc: Option<Arc<ViewIpc>>,
    view_pid: u32,
    started_at: Instant,
    paused: bool,
    preset: String,
    ram_mb: i32,
    is_apk: bool,
    balloon_mib: i32,
    on_top: bool,
}

impl VmProc {
    fn set_muted(&self, muted: bool) {
        let mut state = self.volume.lock().unwrap();
        let busy = state.pending.is_some();
        if !state.request(muted) {
            return;
        }
        if let Some(ipc) = &self.ipc {
            ipc.send_json(json!({"cmd": "set-muted", "muted": muted}));
        }
        if busy {
            return;
        }
        let volume = Arc::clone(&self.volume);
        let adb = self.adb.clone();
        tokio::spawn(async move {
            let mut target = muted;
            loop {
                let vol = if target { 0 } else { 10 };
                let cmd = format!("cmd media_session volume --stream 3 --set {vol}");
                let success = adb.shell(&cmd, Duration::from_secs(4)).await.is_ok();
                let Some(next) = volume.lock().unwrap().complete(target, success) else {
                    break;
                };
                target = next;
            }
        });
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FpsLimits {
    pub fg: i32,
    pub bg: i32,
    pub hidden: i32,
    pub afk: bool,
}

struct DriverState {
    procs: HashMap<String, VmProc>,
    starting: HashMap<String, watch::Sender<bool>>,
    metrics: HashMap<String, DeviceMetrics>,
    perf_mode: String,
    focus_audio: bool,
    focused_id: String,
    keep_running: HashMap<String, bool>,
    user_muted: HashMap<String, bool>,
    badges: HashMap<String, ViewBadge>,
    orient_modes: HashMap<String, String>,
    sync_roles: HashMap<String, (String, usize)>,
    balloon_gov_running: bool,
    host_busy: bool,
    windows_hidden: bool,
    hotkeys_enabled: bool,
    view_order: Vec<String>,
    view_dims: HashMap<String, (i32, i32)>,
    view_app_mode: HashMap<String, bool>,
    work_area: Option<window::Rect>,
}

type MasterInputCb = Arc<dyn Fn(&str, ViewInputEvent) + Send + Sync>;
type ViewStateCb = Arc<dyn Fn(&str, &str, bool) + Send + Sync>;
type ExitCb = Arc<dyn Fn(&str) + Send + Sync>;

pub struct AvoDriver {
    dirs: Dirs,
    state: Arc<Mutex<DriverState>>,
    on_master_input: Mutex<Option<MasterInputCb>>,
    on_view_state: Mutex<Option<ViewStateCb>>,
    on_exit: Mutex<Option<ExitCb>>,
}

impl AvoDriver {
    pub fn new(dirs: Dirs) -> Arc<Self> {
        Arc::new(Self {
            dirs,
            state: Arc::new(Mutex::new(DriverState {
                procs: HashMap::new(),
                starting: HashMap::new(),
                metrics: HashMap::new(),
                perf_mode: "normal".into(),
                focus_audio: false,
                focused_id: String::new(),
                keep_running: HashMap::new(),
                user_muted: HashMap::new(),
                badges: HashMap::new(),
                orient_modes: HashMap::new(),
                sync_roles: HashMap::new(),
                balloon_gov_running: false,
                host_busy: false,
                windows_hidden: false,
                hotkeys_enabled: true,
                view_order: Vec::new(),
                view_dims: HashMap::new(),
                view_app_mode: HashMap::new(),
                work_area: None,
            })),
            on_master_input: Mutex::new(None),
            on_view_state: Mutex::new(None),
            on_exit: Mutex::new(None),
        })
    }

    pub fn set_on_view_state(&self, cb: ViewStateCb) {
        *self.on_view_state.lock().unwrap() = Some(cb);
    }

    pub fn set_on_master_input(&self, cb: MasterInputCb) {
        *self.on_master_input.lock().unwrap() = Some(cb);
    }

    pub fn set_on_exit(&self, cb: ExitCb) {
        *self.on_exit.lock().unwrap() = Some(cb);
    }

    pub fn runtime(&self) -> Option<AvoRuntime> {
        AvoRuntime::discover(&self.dirs)
    }

    pub fn set_focus_audio(&self, on: bool) {
        self.state.lock().unwrap().focus_audio = on;
    }

    pub fn focus_audio(&self) -> bool {
        self.state.lock().unwrap().focus_audio
    }

    pub fn set_hotkeys_enabled(&self, on: bool) {
        self.state.lock().unwrap().hotkeys_enabled = on;
    }

    pub fn set_perf_mode(&self, mode: &str) {
        let m = match mode {
            "eco" | "afk" => mode,
            _ => "normal",
        };
        self.state.lock().unwrap().perf_mode = m.to_string();
        self.broadcast_fps();
    }

    pub fn set_keep_running(&self, device_id: &str, on: bool) {
        {
            let mut st = self.state.lock().unwrap();
            if on {
                st.keep_running.insert(device_id.to_string(), true);
            } else {
                st.keep_running.remove(device_id);
            }
        }
        self.broadcast_fps();
    }

    pub fn afk_count(&self) -> usize {
        let st = self.state.lock().unwrap();
        st.procs
            .iter()
            .filter(|(id, p)| {
                p.preset == "afk" || *st.keep_running.get(*id).unwrap_or(&false)
            })
            .count()
    }

    pub fn is_running_or_starting(&self, device_id: &str) -> bool {
        let st = self.state.lock().unwrap();
        st.procs.contains_key(device_id) || st.starting.contains_key(device_id)
    }

    pub fn is_landscape(&self, device_id: &str) -> bool {
        let st = self.state.lock().unwrap();
        if let Some(m) = st.orient_modes.get(device_id) {
            if m == "landscape" {
                return true;
            }
            if m == "portrait" {
                return false;
            }
        }
        let bounds = self.dirs.mobile_device(device_id).join("window.json");
        fs::read_to_string(&bounds)
            .ok()
            .and_then(|s| serde_json::from_str::<SavedWindow>(&s).ok())
            .map(|w| w.landscape)
            .unwrap_or(false)
    }

    pub fn is_afk_background(&self, device_id: &str) -> bool {
        let st = self.state.lock().unwrap();
        st.procs.get(device_id).is_some_and(|p| {
            p.view_pid == 0
                && (p.preset == "afk" || *st.keep_running.get(device_id).unwrap_or(&false))
        })
    }

    pub async fn adopt_running(self: &Arc<Self>, devices: &[Device]) {
        for dev in devices {
            let short_id: String = dev.id.chars().take(12).collect();
            let rt_dir = std::env::temp_dir().join(format!("ap-avo-{short_id}"));
            let ctrl_sock = rt_dir.join("control.sock");
            let vsock_sock = rt_dir.join("vsock.sock");
            if !ctrl_sock.exists() {
                continue;
            }
            if send_control(&ctrl_sock, "status").await.is_err() {
                continue;
            }
            let pid = fs::read_to_string(rt_dir.join("vmm.pid"))
                .ok()
                .and_then(|s| s.trim().parse::<i32>().ok())
                .unwrap_or(0);
            if pid <= 0 {
                continue;
            }
            let Ok(bridge) = AdbBridge::start(vsock_sock).await else {
                continue;
            };
            let adb_port = bridge.port;
            let adb_bin = self
                .runtime()
                .map(|r| r.adb_bin)
                .unwrap_or_else(|| PathBuf::from("adb"));
            let adb = Adb::new(adb_bin, format!("127.0.0.1:{adb_port}"));
            let pid_start_time = process::pid_start_time(pid).unwrap_or_default();
            let proc_entry = VmProc {
                _boot_lifetime: None,
                device_id: dev.id.clone(),
                volume: Default::default(),
                pid,
                pid_start_time,
                rt_dir,
                ctrl_sock,
                adb,
                adb_port,
                bridge: Some(bridge),
                vnet: None,
                ipc: None,
                view_pid: 0,
                started_at: Instant::now(),
                paused: false,
                preset: dev.preset.clone(),
                ram_mb: if dev.ram_mb > 0 { dev.ram_mb } else { 3072 },
                is_apk: dev.is_apk(),
                balloon_mib: 0,
                on_top: false,
            };
            let mut st = self.state.lock().unwrap();
            let inserted = !st.procs.contains_key(&dev.id);
            st.procs.entry(dev.id.clone()).or_insert(proc_entry);
            drop(st);
            if inserted {
                let this_watch = Arc::clone(self);
                let id_watch = dev.id.clone();
                tokio::spawn(async move {
                    loop {
                        tokio::time::sleep(Duration::from_secs(3)).await;
                        if !process::alive(pid) {
                            let removed = {
                                let mut st = this_watch.state.lock().unwrap();
                                match st.procs.get(&id_watch) {
                                    Some(p) if p.pid == pid => st.procs.remove(&id_watch),
                                    _ => None,
                                }
                            };
                            if let Some(mut p) = removed {
                                if let Some(b) = p.bridge.take() {
                                    b.close();
                                }
                                this_watch.broadcast_fps();
                                if let Some(cb) = this_watch.on_exit.lock().unwrap().clone() {
                                    cb(&id_watch);
                                }
                            }
                            break;
                        }
                    }
                });
            }
        }
        self.broadcast_fps();
        self.ensure_balloon_governor();
    }

    pub fn metrics_for(&self, device_id: &str) -> DeviceMetrics {
        self.state
            .lock()
            .unwrap()
            .metrics
            .get(device_id)
            .cloned()
            .unwrap_or_default()
    }

    pub fn shared_dir(&self, device_id: &str) -> PathBuf {
        let p = self.dirs.mobile_device(device_id).join("shared");
        let _ = fs::create_dir_all(&p);
        p
    }

    pub fn send_to_afk(&self, device_id: &str) -> Result<(), String> {
        let (ipc, old_vpid, moves) = {
            let mut st = self.state.lock().unwrap();
            st.keep_running.insert(device_id.to_string(), true);
            let p = st
                .procs
                .get_mut(device_id)
                .ok_or_else(|| format!("device {device_id} is not running"))?;
            let ipc = p.ipc.take();
            let vpid = std::mem::take(&mut p.view_pid);
            let moves = remove_view_state_locked(&mut st, device_id)
                .map(|app_mode| rearrange_open_views_locked(&mut st, app_mode))
                .unwrap_or_default();
            (ipc, vpid, moves)
        };
        if let Some(ipc) = ipc {
            ipc.send_json(json!({"cmd": "set-visible", "visible": false}));
            ipc.close();
        }
        if old_vpid > 0 {
            process::kill_tree(old_vpid as i32);
        }
        send_view_frames(&moves, true);
        self.broadcast_fps();
        Ok(())
    }

    pub fn window_muted(&self, device_id: &str) -> bool {
        *self
            .state
            .lock()
            .unwrap()
            .user_muted
            .get(device_id)
            .unwrap_or(&false)
    }

    pub fn set_window_muted(&self, device_id: &str, muted: bool) -> Result<(), String> {
        let mut st = self.state.lock().unwrap();
        st.user_muted.insert(device_id.to_string(), muted);
        if let Some(p) = st.procs.get(device_id) {
            p.set_muted(muted);
        }
        Ok(())
    }

    pub fn window_on_top(&self, device_id: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .procs
            .get(device_id)
            .map(|p| p.on_top)
            .unwrap_or(false)
    }

    pub fn set_window_on_top(&self, device_id: &str, on_top: bool) -> Result<(), String> {
        let ipc = {
            let mut st = self.state.lock().unwrap();
            if let Some(p) = st.procs.get_mut(device_id) {
                p.on_top = on_top;
                p.ipc.clone()
            } else {
                None
            }
        };
        if let Some(ipc) = ipc {
            ipc.send_json(json!({"cmd": "set-on-top", "onTop": on_top}));
        }
        Ok(())
    }

    pub fn set_orientation(&self, device_id: &str, mode: &str) -> Result<(), String> {
        let (ipc, adb) = {
            let mut st = self.state.lock().unwrap();
            st.orient_modes
                .insert(device_id.to_string(), mode.to_string());
            let p = st.procs.get(device_id);
            (
                p.and_then(|p| p.ipc.clone()),
                p.map(|p| p.adb.clone()),
            )
        };
        if let Some(ipc) = ipc {
            if mode == "landscape" || mode == "portrait" {
                ipc.send_json(json!({
                    "cmd": "set-orientation",
                    "landscape": mode == "landscape",
                    "silent": false
                }));
            } else {
                ipc.send_json(json!({"cmd": "set-orientation", "mode": "auto", "silent": false}));
            }
        }
        if let Some(adb) = adb {
            let cmd = match mode {
                "landscape" => "settings put system accelerometer_rotation 0; settings put system user_rotation 1",
                "portrait" => "settings put system accelerometer_rotation 0; settings put system user_rotation 0",
                _ => "settings put system accelerometer_rotation 1",
            };
            tokio::spawn(async move {
                let _ = adb.shell(cmd, Duration::from_secs(4)).await;
            });
        }
        Ok(())
    }

    pub fn set_sync_role(&self, device_id: &str, role: &str, count: usize) {
        let ipc = {
            let mut st = self.state.lock().unwrap();
            if role.is_empty() {
                st.sync_roles.remove(device_id);
            } else {
                st.sync_roles
                    .insert(device_id.to_string(), (role.to_string(), count));
            }
            st.procs.get(device_id).and_then(|p| p.ipc.clone())
        };
        if let Some(ipc) = ipc {
            ipc.send_json(json!({"cmd": "sync-role", "role": role, "count": count}));
        }
    }

    pub fn send_view_input(&self, device_id: &str, ev: &ViewInputEvent) {
        let ipc = self
            .state
            .lock()
            .unwrap()
            .procs
            .get(device_id)
            .and_then(|p| p.ipc.clone());
        if let Some(ipc) = ipc {
            ipc.send_json(json!({
                "cmd": "inject-input",
                "kind": ev.kind,
                "phase": ev.phase,
                "rx": ev.rx,
                "ry": ev.ry,
                "dy": ev.dy,
                "code": ev.code,
                "down": ev.down,
                "text": ev.text,
            }));
        }
    }

    pub fn arrange_windows(&self, layout: &str) -> usize {
        self.arrange_windows_group(layout, false)
    }

    pub fn arrange_windows_group(&self, layout: &str, app_mode: bool) -> usize {
        let moves = {
            let mut st = self.state.lock().unwrap();
            let area = cached_work_area_locked(&mut st);
            arrange_open_views_with_layout_locked(&st, area, layout, app_mode)
        };
        let n = moves.len();
        send_view_frames(&moves, false);
        n
    }

    pub fn notify_agent_input(&self, device_id: &str) {
        #[cfg(target_os = "macos")]
        {
            let ipc = self.state.lock().unwrap().procs.get(device_id).and_then(|p| p.ipc.clone());
            if let Some(ipc) = ipc {
                ipc.send_json(json!({"cmd": "agent-input"}));
            }
        }
        #[cfg(not(target_os = "macos"))]
        let _ = device_id;
    }

    pub fn set_badge(&self, device_id: &str, badge: ViewBadge) {
        let ipc = {
            let mut st = self.state.lock().unwrap();
            st.badges.insert(device_id.to_string(), badge.clone());
            st.procs.get(device_id).and_then(|p| p.ipc.clone())
        };
        if let Some(ipc) = ipc {
            ipc.send_json(json!({
                "cmd": "badge",
                "country": badge.country,
                "status": badge.status,
                "label": badge.label,
            }));
        }
    }

    pub fn fps_limits_for(&self, dev_id: &str) -> FpsLimits {
        let st = self.state.lock().unwrap();
        fps_limits_locked(&st, dev_id)
    }

    pub fn broadcast_fps(&self) {
        let items: Vec<(Arc<ViewIpc>, FpsLimits, bool)> = {
            let st = self.state.lock().unwrap();
            st.procs
                .iter()
                .filter_map(|(id, p)| {
                    let ipc = p.ipc.clone()?;
                    let lim = fps_limits_locked(&st, id);
                    let kr = lim.afk || *st.keep_running.get(id).unwrap_or(&false);
                    Some((ipc, lim, kr))
                })
                .collect()
        };
        for (ipc, lim, kr) in items {
            ipc.send_json(json!({
                "cmd": "set-fps",
                "fg": lim.fg,
                "bg": lim.bg,
                "hidden": lim.hidden,
                "afk": lim.afk,
                "keepRunning": kr,
            }));
        }
    }

    pub fn toggle_all_windows_visible(&self) -> bool {
        let (visible, ipcs): (bool, Vec<Arc<ViewIpc>>) = {
            let mut st = self.state.lock().unwrap();
            st.windows_hidden = !st.windows_hidden;
            let vis = !st.windows_hidden;
            let list = st.procs.values().filter_map(|p| p.ipc.clone()).collect();
            (vis, list)
        };
        for ipc in ipcs {
            ipc.send_json(json!({"cmd": "set-visible", "visible": visible}));
        }
        visible
    }

    pub fn running_devices(&self) -> Vec<MobileRun> {
        let st = self.state.lock().unwrap();
        let mut out: Vec<MobileRun> = st
            .procs
            .values()
            .map(|p| MobileRun {
                device_id: p.device_id.clone(),
                pid: p.pid,
                pid_start_time: p.pid_start_time.clone(),
                adb_port: p.adb_port,
                relay_port: 0,
                state: if p.paused {
                    "paused".into()
                } else {
                    "running".into()
                },
                phase: String::new(),
                error: String::new(),
            })
            .collect();
        for id in st.starting.keys() {
            if !st.procs.contains_key(id) {
                out.push(MobileRun {
                    device_id: id.clone(),
                    pid: 0,
                    pid_start_time: String::new(),
                    adb_port: 0,
                    relay_port: 0,
                    state: "starting".into(),
                    phase: "boot".into(),
                    error: String::new(),
                });
            }
        }
        out
    }

    pub fn adb_for(&self, device_id: &str) -> Option<Adb> {
        self.state
            .lock()
            .unwrap()
            .procs
            .get(device_id)
            .map(|p| p.adb.clone())
    }

    pub fn set_upstream(&self, device_id: &str, up: Option<Upstream>) -> Result<(), String> {
        let st = self.state.lock().unwrap();
        let Some(p) = st.procs.get(device_id) else {
            return Ok(());
        };
        if let Some(ref vnet) = p.vnet {
            let d = match up {
                Some(u) => VnetDialer::Proxy(u),
                None => VnetDialer::Direct,
            };
            vnet.set_dialer(d);
        }
        Ok(())
    }

    pub async fn send_control_cmd(&self, device_id: &str, cmd: &str) -> Result<String, String> {
        let sock = {
            let st = self.state.lock().unwrap();
            st.procs
                .get(device_id)
                .map(|p| p.ctrl_sock.clone())
                .ok_or_else(|| format!("device {device_id} not running"))?
        };
        send_control(&sock, cmd).await
    }

    pub async fn start(
        self: &Arc<Self>,
        dev: &Device,
        upstream: Option<Upstream>,
    ) -> Result<MobileRun, String> {
        self.start_with_options(dev, upstream, StartOptions::default())
            .await
    }

    pub async fn start_with_options(
        self: &Arc<Self>,
        dev: &Device,
        upstream: Option<Upstream>,
        opts: StartOptions,
    ) -> Result<MobileRun, String> {
        let (cancel, mut cancelled) = watch::channel(false);
        let existing = {
            let mut st = self.state.lock().unwrap();
            if let Some(p) = st.procs.get(&dev.id) {
                Some(MobileRun {
                    device_id: p.device_id.clone(),
                    pid: p.pid,
                    pid_start_time: p.pid_start_time.clone(),
                    adb_port: p.adb_port,
                    relay_port: 0,
                    state: if p.paused {
                        "paused".into()
                    } else {
                        "running".into()
                    },
                    phase: String::new(),
                    error: String::new(),
                })
            } else if st.starting.contains_key(&dev.id) {
                return Ok(MobileRun {
                    device_id: dev.id.clone(),
                    pid: 0,
                    pid_start_time: String::new(),
                    adb_port: 0,
                    relay_port: 0,
                    state: "starting".into(),
                    phase: "boot".into(),
                    error: String::new(),
                });
            } else {
                st.starting.insert(dev.id.clone(), cancel);
                None
            }
        };
        if let Some(run) = existing {
            if !opts.headless {
                self.show_window(dev).await?;
            }
            return Ok(run);
        }

        struct Starting<'a>(&'a AvoDriver, &'a str);
        impl Drop for Starting<'_> {
            fn drop(&mut self) {
                self.0.state.lock().unwrap().starting.remove(self.1);
            }
        }
        let _starting = Starting(self, &dev.id);
        let permit = tokio::select! {
            biased;
            _ = cancelled.changed() => return Err("Mobile start cancelled".into()),
            result = crate::boot_gate::acquire(dev.ram_mb) => result?,
        };
        self.start_inner(dev, upstream, opts, permit, cancelled)
            .await
    }

    async fn start_inner(
        self: &Arc<Self>,
        dev: &Device,
        upstream: Option<Upstream>,
        opts: StartOptions,
        permit: crate::boot_gate::BootPermit,
        mut cancelled: watch::Receiver<bool>,
    ) -> Result<MobileRun, String> {
        let t0 = Instant::now();
        let rt = self
            .runtime()
            .ok_or_else(|| "AVO runtime is not installed".to_string())?;
        if !rt.image_dir.is_dir() {
            return Err(format!(
                "Cuttlefish Android image directory not found at {}",
                rt.image_dir.display()
            ));
        }

        let dev_dir = self.dirs.mobile_device(&dev.id);
        let inst_dir = dev_dir.join("inst");
        fs::create_dir_all(&inst_dir).map_err(|e| e.to_string())?;
        let shared_dir = self.shared_dir(&dev.id);

        // Short runtime dir path so Unix domain sockets never hit the 104-byte macOS sun_path limit.
        let short_id: String = dev.id.chars().take(12).collect();
        let rt_dir = std::env::temp_dir().join(format!("ap-avo-{short_id}"));
        let _ = fs::remove_dir_all(&rt_dir);
        fs::create_dir_all(&rt_dir).map_err(|e| e.to_string())?;

        let net_sock = rt_dir.join("net.sock");
        let vsock_sock = rt_dir.join("vsock.sock");
        let ctrl_sock = rt_dir.join("control.sock");

        let mac_str = mac_for(&dev.id);
        let mac = Vnet::parse_mac(&mac_str)?;
        let dialer = match upstream {
            Some(u) => VnetDialer::Proxy(u),
            None => VnetDialer::Direct,
        };
        let vnet = Vnet::start(VnetConfig {
            dialer,
            mac,
            socket_path: net_sock.clone(),
        })?;

        let (w, h, dpi) = screen_of(dev);
        let ram_mb = if dev.ram_mb > 0 { dev.ram_mb } else { 3072 };
        let cpus = if dev.cpus > 0 { dev.cpus } else { 4 };
        let is_apk = dev.is_apk();
        let is_afk = dev.preset == "afk" || is_apk;
        let is_a12 = rt.image_version.starts_with("a12") || dev.image_version.starts_with("a12");
        let spec = build_launch_spec(dev, is_a12);

        // Select shared super image honoring dev.with_gms without ever wiping a legacy GMS image.
        let super_path = if dev.with_gms {
            let gms = rt.image_dir.join("super-gms.img");
            if gms.exists() {
                gms
            } else {
                let inst_super = inst_dir.join("super.img");
                if inst_super.exists() {
                    inst_super
                } else {
                    rt.image_dir.join("super.img")
                }
            }
        } else {
            rt.image_dir.join("super.img")
        };

        let mut args = vec![
            "cuttlefish".to_string(),
            rt.image_dir.to_string_lossy().into_owned(),
            "--instance".into(),
            inst_dir.to_string_lossy().into_owned(),
            "--runtime".into(),
            rt_dir.to_string_lossy().into_owned(),
            "--cpus".into(),
            cpus.to_string(),
            "--mem".into(),
            ram_mb.to_string(),
            "--display".into(),
            format!("{w}x{h}"),
            "--density".into(),
            dpi.to_string(),
            "--net-unix".into(),
            net_sock.to_string_lossy().into_owned(),
            "--net-mac".into(),
            mac_str,
            "--no-microphone".into(),
        ];

        if !is_afk {
            args.push("--cameras".into());
            args.push("back,front".into());
        }
        if std::env::var("ANYPROFILE_AVO_DISABLE_SHARED_DIR").as_deref() != Ok("1") {
            args.push("--shared-dir".into());
            args.push(shared_dir.to_string_lossy().into_owned());
        }
        if std::env::var("ANYPROFILE_AVO_DISABLE_HW_CODEC").as_deref() != Ok("1") {
            args.push("--hw-codec".into());
        }
        match std::env::var("ANYPROFILE_AVO_GPU_MODE")
            .unwrap_or_default()
            .trim()
        {
            "2d" => {
                args.push("--gpu".into());
                args.push("2d".into());
            }
            "gfxstream-gles" => {
                args.push("--gpu".into());
                args.push("gfxstream-gles".into());
                args.push("--gfxstream-dir".into());
                args.push(rt.gfxstream_dir.to_string_lossy().into_owned());
            }
            _ => {
                args.push("--gpu".into());
                args.push("gfxstream".into());
                args.push("--gfxstream-dir".into());
                args.push(rt.gfxstream_dir.to_string_lossy().into_owned());
            }
        }
        if super_path.exists() {
            args.push("--super".into());
            args.push(super_path.to_string_lossy().into_owned());
        }

        let perf_mode = self.state.lock().unwrap().perf_mode.clone();
        if dev.preset == "interactive" {
            args.push("--refresh-rate".into());
            args.push("120".into());
        } else if is_afk || perf_mode != "normal" {
            args.push("--refresh-rate".into());
            args.push("30".into());
        }

        if !spec.properties_text.is_empty() {
            let prop_file = inst_dir.join("identity.prop");
            fs::write(&prop_file, &spec.properties_text).map_err(|e| e.to_string())?;
            args.push("--properties".into());
            args.push(prop_file.to_string_lossy().into_owned());
        }
        if !spec.hardware.is_empty() {
            args.push("--hardware".into());
            args.push(spec.hardware);
        }
        if !spec.cpu_clusters.is_empty() {
            args.push("--cpu-clusters".into());
            args.push(spec.cpu_clusters);
        }

        let log_file = fs::File::create(inst_dir.join("vmm.log")).map_err(|e| e.to_string())?;
        let log_err = log_file.try_clone().map_err(|e| e.to_string())?;
        if *self.state.lock().unwrap().starting[&dev.id].borrow() {
            vnet.close();
            let _ = fs::remove_dir_all(&rt_dir);
            return Err("Mobile start cancelled".into());
        }
        let mut child = Command::new(&rt.vmm_bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err))
            .spawn()
            .map_err(|e| format!("spawn anyprofile-vmm: {e}"))?;

        let pid = child.id() as i32;
        let pid_start_time = process::pid_start_time(pid).unwrap_or_default();
        let bridge = match AdbBridge::start(vsock_sock).await {
            Ok(b) => b,
            Err(e) => {
                let _ = child.kill();
                let _ = child.wait();
                vnet.close();
                let _ = fs::remove_dir_all(&rt_dir);
                return Err(e);
            }
        };
        let control = tokio::select! {
            _ = cancelled.changed() => Err("Mobile start cancelled".into()),
            ready = wait_control_socket(&ctrl_sock, &mut child, CONTROL_SOCKET_TIMEOUT) => ready,
        };
        if let Err(e) = control {
            let _ = child.kill();
            let _ = child.wait();
            bridge.close();
            vnet.close();
            let _ = fs::remove_dir_all(&rt_dir);
            return Err(e);
        }
        let adb_port = bridge.port;
        let adb = Adb::for_port(&rt.adb_bin, adb_port);

        let (lifetime, stopped) = tokio::sync::oneshot::channel();
        let proc_entry = VmProc {
            _boot_lifetime: Some(lifetime),
            device_id: dev.id.clone(),
            volume: Default::default(),
            pid,
            pid_start_time: pid_start_time.clone(),
            rt_dir: rt_dir.clone(),
            ctrl_sock: ctrl_sock.clone(),
            adb: adb.clone(),
            adb_port,
            bridge: Some(bridge),
            vnet: Some(vnet),
            ipc: None,
            view_pid: 0,
            started_at: Instant::now(),
            paused: false,
            preset: dev.preset.clone(),
            ram_mb,
            is_apk,
            balloon_mib: 0,
            on_top: false,
        };
        let _ = fs::write(rt_dir.join("vmm.pid"), pid.to_string());
        if let Some(badge) = opts.badge.clone() {
            self.set_badge(&dev.id, badge);
        }
        {
            let mut st = self.state.lock().unwrap();
            if *st.starting[&dev.id].borrow() {
                drop(st);
                let _ = child.kill();
                let _ = child.wait();
                if let Some(bridge) = &proc_entry.bridge { bridge.close(); }
                if let Some(vnet) = &proc_entry.vnet { vnet.close(); }
                let _ = fs::remove_dir_all(&rt_dir);
                return Err("Mobile start cancelled".into());
            }
            st.procs.insert(dev.id.clone(), proc_entry);
            st.metrics.insert(
                dev.id.clone(),
                DeviceMetrics {
                    boot_ms: t0.elapsed().as_millis() as i64,
                    start_ms: t0.elapsed().as_millis() as i64,
                    reset_ms: 0,
                    adb_port,
                    headless: false,
                    actions: 0,
                    last_action_ms: 0,
                    snapshot_ms: 0,
                },
            );
        }

        // Background reaper: cleans up Vnet, AdbBridge, ViewIpc, view_child & notifies UI on VMM exit/crash.
        let this_reap = Arc::clone(self);
        let dev_id_reap = dev.id.clone();
        let pid_reap = pid;
        tokio::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || child.wait()).await;
            let (removed, moves) = {
                let mut st = this_reap.state.lock().unwrap();
                match st.procs.get(&dev_id_reap) {
                    Some(p) if p.pid == pid_reap => {
                        let rem = st.procs.remove(&dev_id_reap);
                        let moves = remove_view_state_locked(&mut st, &dev_id_reap)
                            .map(|app_mode| rearrange_open_views_locked(&mut st, app_mode))
                            .unwrap_or_default();
                        (rem, moves)
                    }
                    _ => (None, Vec::new()),
                }
            };
            if let Some(mut p) = removed {
                if let Some(ref ipc) = p.ipc {
                    ipc.close();
                }
                if p.view_pid > 0 {
                    process::kill_tree(p.view_pid as i32);
                }
                if let Some(b) = p.bridge.take() {
                    b.close();
                }
                if let Some(v) = p.vnet.take() {
                    v.close();
                }
                let _ = fs::remove_dir_all(&p.rt_dir);
                p.adb.disconnect().await;
                send_view_frames(&moves, true);
                this_reap.broadcast_fps();
                if let Some(cb) = this_reap.on_exit.lock().unwrap().clone() {
                    cb(&dev_id_reap);
                }
            }
        });

        self.broadcast_fps();
        self.ensure_balloon_governor();

        // Post-boot optimization, stale PackageInstaller recovery, AnyHome sync, and proxy locale/GPS injection.
        let adb_bg = adb.clone();
        let trim_afk = is_afk;
        let is_apk_bg = is_apk;
        let tz_opt = opts.timezone;
        let locale_opt = opts.locale;
        let country_opt = opts.country;
        let lat_opt = opts.lat;
        let lon_opt = opts.lon;
        let post_boot = async move {
            let ready = adb_bg.wait_boot(crate::adb::BOOT_TIMEOUT).await.is_ok();
            drop(permit);
            if ready {
                // No Bluetooth HCI controller is attached; disable com.android.bluetooth and clear its crash dialog if it fired during boot.
                let _ = adb_bg
                    .shell(
                        "settings put global bluetooth_on 0 >/dev/null 2>&1; pm disable-user --user 0 com.android.bluetooth >/dev/null 2>&1; am force-stop com.android.bluetooth >/dev/null 2>&1; dumpsys window displays | grep -q 'Application Error: com.android.bluetooth' && input keyevent KEYCODE_BACK >/dev/null 2>&1 || true",
                        Duration::from_secs(10),
                    )
                    .await;
                cleanup_stale_install_sessions(&adb_bg).await;
                let mut script = String::from(
                    "for t in Scheduler AudioFlinger Finsky PhBaseOp AsyncOperation RILJ; do setprop log.tag.$t ERROR; done",
                );
                if trim_afk {
                    script.push_str(
                        "; settings put global window_animation_scale 0; settings put global transition_animation_scale 0; settings put global animator_duration_scale 0; dumpsys deviceidle unforce >/dev/null 2>&1 || true",
                    );
                }
                if !tz_opt.is_empty() && tz_opt.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '_' | '-' | '+')) {
                    script.push_str(&format!(
                        "; setprop persist.sys.timezone {tz_opt}; service call alarm 3 s16 {tz_opt} >/dev/null 2>&1 || true"
                    ));
                }
                if !locale_opt.is_empty() && locale_opt.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')) {
                    script.push_str(&format!("; setprop persist.sys.locale {locale_opt}"));
                }
                if !country_opt.is_empty() && country_opt.chars().all(|c| c.is_ascii_alphabetic()) {
                    let cc = country_opt.to_ascii_lowercase();
                    script.push_str(&format!(
                        "; setprop gsm.sim.operator.iso-country {cc}; setprop gsm.operator.iso-country {cc}"
                    ));
                }
                let _ = adb_bg.shell(&script, Duration::from_secs(12)).await;
                if !is_apk_bg {
                    ensure_anyhome_installed(&adb_bg).await;
                }
                if let (Some(lat), Some(lon)) = (lat_opt, lon_opt) {
                    let _ = adb_bg
                        .shell(
                            &format!(
                                "cmd location providers set-test-provider-enabled gps true 2>/dev/null || true; cmd location providers set-test-provider-location gps --location {lat:.6},{lon:.6} 2>/dev/null || true"
                            ),
                            Duration::from_secs(6),
                        )
                        .await;
                }
            }
        };
        tokio::spawn(async move {
            tokio::select! {
                biased;
                _ = stopped => (),
                _ = post_boot => (),
            }
        });

        if !opts.headless
            && let Err(e) = self.show_window(dev).await
        {
            let _ = self.stop(&dev.id).await;
            return Err(e);
        }

        Ok(MobileRun {
            device_id: dev.id.clone(),
            pid,
            pid_start_time,
            adb_port,
            relay_port: 0,
            state: "running".into(),
            phase: String::new(),
            error: String::new(),
        })
    }

    pub async fn show_window(self: &Arc<Self>, dev: &Device) -> Result<(), String> {
        let rt = self
            .runtime()
            .ok_or_else(|| "AVO runtime is not installed".to_string())?;
        if !rt.view_bin.exists() {
            return Err(format!(
                "anyprofile-view binary not found at {}",
                rt.view_bin.display()
            ));
        }

        let app_mode = dev.is_apk();

        // Focus existing viewport if still alive in the same mode, otherwise cleanly respawn.
        let (rt_dir, ctrl_sock, adb_port, old_ipc, old_vpid) = {
            let mut st = self.state.lock().unwrap();
            let mode_matches = st.view_app_mode.get(&dev.id).copied() == Some(app_mode);
            let p = st
                .procs
                .get_mut(&dev.id)
                .ok_or_else(|| format!("device {} is not running", dev.id))?;
            let vpid = p.view_pid as i32;
            if mode_matches && p.ipc.as_ref().is_some_and(|ipc| ipc.reveal(vpid)) {
                drop(st);
                tokio::task::spawn_blocking(move || window::activate(vpid));
                return Ok(());
            }
            (
                p.rt_dir.clone(),
                p.ctrl_sock.clone(),
                p.adb_port,
                p.ipc.take(),
                std::mem::take(&mut p.view_pid),
            )
        };
        if let Some(ipc) = old_ipc {
            ipc.close();
        }
        if old_vpid > 0 {
            process::kill_tree(old_vpid as i32);
        }

        let ipc_sock = rt_dir.join("view.sock");
        let bounds_file = self.dirs.mobile_device(&dev.id).join("window.json");
        let saved_opt: Option<SavedWindow> = fs::read(&bounds_file)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        let rail_w = if app_mode { 0 } else { WINDOW_RAIL_W };
        let (eff_w, eff_h) = {
            let st = self.state.lock().unwrap();
            let orient_mode = st.orient_modes.get(&dev.id).map(|s| s.as_str()).unwrap_or("");
            effective_guest_dims(dev, saved_opt, orient_mode)
        };

        let (initial_rect, is_auto_tiled, sibling_moves) = {
            let mut st = self.state.lock().unwrap();
            let area = cached_work_area_locked(&mut st);
            track_view_order_locked(&mut st.view_order, &dev.id);
            st.view_dims.insert(dev.id.clone(), (eff_w, eff_h));
            st.view_app_mode.insert(dev.id.clone(), app_mode);
            if view_ids_in_group_locked(&st, app_mode).len() == 1 {
                let rect = match saved_opt {
                    Some(s) if saved_size_usable(s, eff_w, eff_h, area) => {
                        clamp_single_window(s, eff_w, eff_h, rail_w, area)
                    }
                    _ => single_phone_window(area, eff_w, eff_h, rail_w),
                };
                (rect, false, Vec::new())
            } else {
                let slots = compute_expose_slots_locked(&st, area, app_mode);
                let mut my_rect = single_phone_window(area, eff_w, eff_h, rail_w);
                let mut moves = Vec::new();
                for (id, rect) in slots {
                    if id == dev.id {
                        my_rect = rect;
                    } else if let Some(ipc) = st.procs.get(&id).and_then(|p| p.ipc.clone()) {
                        moves.push((ipc, rect));
                    }
                }
                (my_rect, true, moves)
            }
        };
        send_view_frames(&sibling_moves, true);

        let on_top = saved_opt.is_some_and(|s| s.on_top && !s.unpinned);
        let muted = saved_opt.is_some_and(|s| s.muted);

        let this_conn = Arc::clone(self);
        let dev_id_conn = dev.id.clone();
        let this_ev = Arc::clone(self);
        let dev_id_ev = dev.id.clone();
        let ipc = ViewIpc::start(
            ipc_sock.clone(),
            Arc::new(move |v| {
                let (lim, kr, badge, omode, sync_role) = {
                    let st = this_conn.state.lock().unwrap();
                    let lim = fps_limits_locked(&st, &dev_id_conn);
                    let kr = lim.afk || *st.keep_running.get(&dev_id_conn).unwrap_or(&false);
                    (
                        lim,
                        kr,
                        st.badges.get(&dev_id_conn).cloned(),
                        st.orient_modes.get(&dev_id_conn).cloned(),
                        st.sync_roles.get(&dev_id_conn).cloned(),
                    )
                };
                v.send_json(json!({
                    "cmd": "set-fps",
                    "fg": lim.fg,
                    "bg": lim.bg,
                    "hidden": lim.hidden,
                    "afk": lim.afk,
                    "keepRunning": kr,
                }));
                if let Some(om) = omode {
                    if om == "landscape" || om == "portrait" {
                        v.send_json(json!({"cmd": "set-orientation", "landscape": om == "landscape", "silent": true}));
                    } else {
                        v.send_json(json!({"cmd": "set-orientation", "mode": "auto", "silent": true}));
                    }
                }
                if let Some(b) = badge {
                    v.send_json(json!({"cmd": "badge", "country": b.country, "status": b.status, "label": b.label}));
                }
                if let Some((role, count)) = sync_role {
                    v.send_json(json!({"cmd": "sync-role", "role": role, "count": count}));
                }
            }),
            Arc::new(move |ev| {
                this_ev.handle_view_event(&dev_id_ev, ev);
            }),
        )?;

        let title = if dev.name.is_empty() {
            "AnyProfile Mobile"
        } else {
            &dev.name
        };
        let mut args = vec![
            "--control".to_string(),
            ctrl_sock.to_string_lossy().into_owned(),
            "--title".into(),
            title.to_string(),
            "--x".into(),
            initial_rect.x.to_string(),
            "--y".into(),
            initial_rect.y.to_string(),
            "--w".into(),
            initial_rect.w.max(200).to_string(),
            "--h".into(),
            initial_rect.h.max(180).to_string(),
            "--bounds-file".into(),
            bounds_file.to_string_lossy().into_owned(),
            "--adb-bin".into(),
            rt.adb_bin.to_string_lossy().into_owned(),
            "--adb-serial".into(),
            format!("127.0.0.1:{adb_port}"),
            "--owner-pid".into(),
            std::process::id().to_string(),
            "--view-sock".into(),
            ipc_sock.to_string_lossy().into_owned(),
        ];
        if on_top {
            args.push("--on-top".into());
        }
        if muted {
            args.push("--muted".into());
        }
        let keep = dev.preset == "afk"
            || *self
                .state
                .lock()
                .unwrap()
                .keep_running
                .get(&dev.id)
                .unwrap_or(&false);
        if app_mode {
            args.push("--app-mode".into());
            if !keep {
                args.push("--stop-on-close".into());
            }
        }
        if keep {
            args.push("--keep-running".into());
        }
        if is_auto_tiled {
            args.push("--auto-tiled".into());
        }

        let mut child = match Command::new(&rt.view_bin)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                ipc.close();
                let moves = {
                    let mut st = self.state.lock().unwrap();
                    remove_view_state_locked(&mut st, &dev.id)
                        .map(|mode| rearrange_open_views_locked(&mut st, mode))
                        .unwrap_or_default()
                };
                send_view_frames(&moves, true);
                return Err(format!("spawn anyprofile-view: {e}"));
            }
        };
        let vpid = child.id();

        {
            let mut st = self.state.lock().unwrap();
            if let Some(p) = st.procs.get_mut(&dev.id) {
                p.ipc = Some(ipc);
                p.view_pid = vpid;
                p.on_top = on_top;
            }
        }

        let this_view = Arc::clone(self);
        let dev_id_view = dev.id.clone();
        tokio::spawn(async move {
            let _ = tokio::task::spawn_blocking(move || child.wait()).await;
            let moves = {
                let mut st = this_view.state.lock().unwrap();
                let is_cur = st
                    .procs
                    .get(&dev_id_view)
                    .is_some_and(|p| p.view_pid == vpid);
                if is_cur {
                    if let Some(p) = st.procs.get_mut(&dev_id_view) {
                        p.view_pid = 0;
                        p.ipc = None;
                    }
                    remove_view_state_locked(&mut st, &dev_id_view)
                        .map(|mode| rearrange_open_views_locked(&mut st, mode))
                        .unwrap_or_default()
                } else {
                    Vec::new()
                }
            };
            send_view_frames(&moves, true);
            this_view.broadcast_fps();
        });

        self.broadcast_fps();
        Ok(())
    }

    pub async fn stop(&self, device_id: &str) -> Result<(), String> {
        let (removed, moves) = {
            let mut st = self.state.lock().unwrap();
            if let Some(cancel) = st.starting.get(device_id) {
                cancel.send_replace(true);
            }
            let rem = st.procs.remove(device_id);
            let moves = remove_view_state_locked(&mut st, device_id)
                .map(|mode| rearrange_open_views_locked(&mut st, mode))
                .unwrap_or_default();
            (rem, moves)
        };
        if let Some(mut p) = removed {
            p._boot_lifetime.take();
            if let Some(ref ipc) = p.ipc {
                ipc.close();
            }
            if p.view_pid > 0 {
                process::kill_tree(p.view_pid as i32);
            }
            let _ = send_control(&p.ctrl_sock, "quit").await;
            if p.pid > 0 {
                for _ in 0..20 {
                    if !process::alive(p.pid) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(100)).await;
                }
                if process::alive(p.pid) {
                    process::kill_tree(p.pid);
                }
            }
            if let Some(b) = p.bridge.take() {
                b.close();
            }
            if let Some(v) = p.vnet.take() {
                v.close();
            }
            let _ = fs::remove_dir_all(&p.rt_dir);
            p.adb.disconnect().await;
        }
        send_view_frames(&moves, true);
        self.broadcast_fps();
        Ok(())
    }

    pub async fn stop_all(&self) {
        let ids: Vec<String> = {
            let st = self.state.lock().unwrap();
            for cancel in st.starting.values() {
                cancel.send_replace(true);
            }
            st.procs.keys().cloned().collect()
        };
        let futs: Vec<_> = ids.iter().map(|id| self.stop(id)).collect();
        let _ = join_all(futs).await;
    }

    pub async fn compact_disk(&self, device_id: &str) -> Result<(i64, i64, i64), String> {
        let inst_dir = self.dirs.mobile_device(device_id).join("inst");
        let userdata = inst_dir.join("userdata.img");
        if !userdata.exists() {
            return Ok((0, 0, 0));
        }
        let before = allocated_file_bytes(&userdata);
        if let Some(adb) = self.adb_for(device_id) {
            let _ = adb
                .shell("sm fstrim >/dev/null 2>&1 || true", Duration::from_secs(20))
                .await;
        }
        let after = allocated_file_bytes(&userdata);
        Ok((before, after, (before - after).max(0)))
    }

    pub fn clone_instance(&self, src_id: &str, dst_id: &str) -> Result<(), String> {
        let src_dir = self.dirs.mobile_device(src_id).join("inst");
        let dst_dir = self.dirs.mobile_device(dst_id).join("inst");
        if !src_dir.exists() {
            return Ok(());
        }
        fs_cow::clone_dir(&src_dir, &dst_dir).map_err(|e| e.to_string())
    }

    pub fn clone_disk_image(src: &Path, dst: &Path) -> Result<(), String> {
        fs_cow::clone_or_copy(src, dst).map_err(|e| e.to_string())
    }

    fn handle_view_event(self: &Arc<Self>, dev_id: &str, ev: ViewEvent) {
        match ev.ev.as_str() {
            "mute-toggle" => {
                let mut st = self.state.lock().unwrap();
                st.user_muted.insert(dev_id.to_string(), ev.muted);
                if let Some(p) = st.procs.get(dev_id) {
                    let mut volume = p.volume.lock().unwrap();
                    volume.applied = Some(ev.muted);
                    if volume.pending.is_some() {
                        volume.pending = Some(ev.muted);
                    }
                }
            }
            "focus" => {
                self.apply_focus_audio(dev_id);
                self.deflate_balloon_for_focus(dev_id);
            }
            "work-area" => {
                if ev.w >= 400 && ev.h >= 300 {
                    self.state.lock().unwrap().work_area = Some(window::Rect {
                        x: ev.x,
                        y: ev.y,
                        w: ev.w,
                        h: ev.h,
                    });
                }
            }
            "afk-background" => {
                let moves = {
                    let mut st = self.state.lock().unwrap();
                    st.keep_running.insert(dev_id.to_string(), true);
                    if let Some(p) = st.procs.get_mut(dev_id) {
                        p.view_pid = 0;
                        p.ipc = None;
                    }
                    remove_view_state_locked(&mut st, dev_id)
                        .map(|mode| rearrange_open_views_locked(&mut st, mode))
                        .unwrap_or_default()
                };
                send_view_frames(&moves, true);
                self.broadcast_fps();
                if let Some(cb) = self.on_view_state.lock().unwrap().clone() {
                    cb(dev_id, "afk-background", false);
                }
            }
            "window-close" => {
                let moves = {
                    let mut st = self.state.lock().unwrap();
                    st.keep_running.remove(dev_id);
                    if let Some(p) = st.procs.get_mut(dev_id) {
                        p.view_pid = 0;
                        p.ipc = None;
                    }
                    remove_view_state_locked(&mut st, dev_id)
                        .map(|mode| rearrange_open_views_locked(&mut st, mode))
                        .unwrap_or_default()
                };
                send_view_frames(&moves, true);
                if let Some(cb) = self.on_view_state.lock().unwrap().clone() {
                    cb(dev_id, "window-close", false);
                }
                self.broadcast_fps();
            }
            "orientation" => {
                let moves = {
                    let mut st = self.state.lock().unwrap();
                    if ev.w > 0 && ev.h > 0 {
                        st.view_dims.insert(dev_id.to_string(), (ev.w, ev.h));
                    }
                    if let Some(mode) = st.view_app_mode.get(dev_id).copied()
                        && view_ids_in_group_locked(&st, mode).len() >= 2
                    {
                        rearrange_open_views_locked(&mut st, mode)
                    } else {
                        Vec::new()
                    }
                };
                send_view_frames(&moves, true);
                if let Some(cb) = self.on_view_state.lock().unwrap().clone() {
                    cb(dev_id, "orientation", ev.landscape);
                }
            }
            "touch" | "scroll" | "key" | "text" => {
                if let Some(cb) = self.on_master_input.lock().unwrap().clone() {
                    cb(
                        dev_id,
                        ViewInputEvent {
                            kind: ev.ev,
                            phase: ev.phase,
                            rx: ev.rx,
                            ry: ev.ry,
                            dy: ev.dy,
                            code: ev.code,
                            down: ev.down,
                            text: ev.text,
                        },
                    );
                }
            }
            _ => {}
        }
    }

    fn apply_focus_audio(&self, focused_id: &str) {
        let mut st = self.state.lock().unwrap();
        st.focused_id = focused_id.to_string();
        let active = st.focus_audio || st.procs.len() >= 3 || st.perf_mode != "normal";
        if !active || st.procs.len() < 2 {
            return;
        }
        for (id, p) in &st.procs {
            p.set_muted(id != focused_id || st.user_muted.get(id).copied().unwrap_or(false));
        }
    }

    fn deflate_balloon_for_focus(&self, dev_id: &str) {
        let sock = {
            let mut st = self.state.lock().unwrap();
            let Some(p) = st.procs.get_mut(dev_id) else {
                return;
            };
            if p.balloon_mib == 0 {
                return;
            }
            p.balloon_mib = 0;
            p.ctrl_sock.clone()
        };
        tokio::spawn(async move {
            let _ = send_control(&sock, "balloon 0").await;
        });
    }

    fn ensure_balloon_governor(self: &Arc<Self>) {
        {
            let mut st = self.state.lock().unwrap();
            if st.balloon_gov_running || st.procs.len() < 2 {
                return;
            }
            st.balloon_gov_running = true;
        }
        let this = Arc::clone(self);
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(BALLOON_TICK);
            tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            sys::host_cpu_percent();
            tick.tick().await;
            loop {
                tick.tick().await;
                let avail_mib = sys::host_memory()
                    .map(|m| m.avail_bytes >> 20)
                    .unwrap_or(8192);
                let cpu = sys::host_cpu_percent();
                let refresh_fps;
                let (stop_after, todo): (bool, Vec<(String, PathBuf, i32)>) = {
                    let mut st = this.state.lock().unwrap();
                    let n = st.procs.len();
                    let busy = n >= 2 && host_under_pressure(st.host_busy, cpu, avail_mib);
                    refresh_fps = busy != st.host_busy && st.perf_mode == "normal";
                    st.host_busy = busy;
                    if n < 2 {
                        // Release any remaining inflated balloon on the last surviving VM before exiting.
                        let release: Vec<_> = st
                            .procs
                            .iter()
                            .filter(|(_, p)| p.balloon_mib > 0)
                            .map(|(id, p)| (id.clone(), p.ctrl_sock.clone(), 0))
                            .collect();
                        st.balloon_gov_running = false;
                        (true, release)
                    } else {
                        let focused = st.focused_id.clone();
                        let list = st
                            .procs
                            .iter()
                            .filter_map(|(id, p)| {
                                if p.paused {
                                    return None;
                                }
                                let warmed = p.started_at.elapsed() >= BALLOON_WARMUP
                                    && !p.adb.boot_probe_active();
                                let target = desired_balloon_mib(
                                    p.ram_mb,
                                    p.balloon_mib,
                                    n,
                                    avail_mib,
                                    id == &focused,
                                    warmed,
                                );
                                (target != p.balloon_mib)
                                    .then(|| (id.clone(), p.ctrl_sock.clone(), target))
                            })
                            .collect();
                        (false, list)
                    }
                };
                if refresh_fps {
                    this.broadcast_fps();
                }
                for (id, sock, target) in todo {
                    if send_control(&sock, &format!("balloon {target}")).await.is_ok()
                        && let Some(p) = this.state.lock().unwrap().procs.get_mut(&id)
                    {
                        p.balloon_mib = target;
                    }
                }
                if stop_after {
                    return;
                }
            }
        });
    }
}

fn host_under_pressure(busy: bool, cpu: f64, avail_mib: i64) -> bool {
    if busy {
        cpu >= 70.0 || avail_mib < 3072
    } else {
        cpu >= 85.0 || avail_mib < BALLOON_HOST_TIGHT_MIB
    }
}

fn fps_limits_locked(st: &DriverState, dev_id: &str) -> FpsLimits {
    match st.perf_mode.as_str() {
        "afk" => FpsLimits {
            fg: 15,
            bg: 5,
            hidden: 1,
            afk: true,
        },
        "eco" => FpsLimits {
            fg: 30,
            bg: 5,
            hidden: 1,
            afk: false,
        },
        _ => {
            let p = st.procs.get(dev_id);
            let busy = st.host_busy && st.procs.len() >= 2;
            if busy || st.procs.len() >= 3 || p.is_some_and(|p| p.preset == "afk" || p.is_apk) {
                FpsLimits {
                    fg: 30,
                    bg: if busy { 2 } else { 5 },
                    hidden: 1,
                    afk: false,
                }
            } else {
                FpsLimits {
                    fg: 0,
                    bg: 15,
                    hidden: 1,
                    afk: false,
                }
            }
        }
    }
}

fn allocated_file_bytes(path: &Path) -> i64 {
    let Ok(meta) = fs::metadata(path) else {
        return 0;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        (meta.blocks() * 512) as i64
    }
    #[cfg(not(unix))]
    {
        meta.len() as i64
    }
}

const WINDOW_RAIL_W: i32 = 36;
const TITLEBAR_H: i32 = 30;
const EXPOSE_EDGE: i32 = 16;
const EXPOSE_GAP_X: i32 = 14;
const EXPOSE_GAP_Y: i32 = 14;

fn cached_work_area_locked(st: &mut DriverState) -> window::Rect {
    if let Some(area) = st.work_area {
        return area;
    }
    let area = window::work_area().unwrap_or(window::Rect {
        x: 0,
        y: 30,
        w: 1440,
        h: 780,
    });
    st.work_area = Some(area);
    area
}

fn track_view_order_locked(order: &mut Vec<String>, id: &str) {
    if !order.iter().any(|x| x == id) {
        order.push(id.to_string());
    }
}

fn view_ids_in_group_locked(st: &DriverState, app_mode: bool) -> Vec<String> {
    st.view_order
        .iter()
        .filter(|id| st.view_app_mode.get(*id).copied().unwrap_or(false) == app_mode)
        .cloned()
        .collect()
}

fn remove_view_state_locked(st: &mut DriverState, id: &str) -> Option<bool> {
    st.view_order.retain(|x| x != id);
    st.view_dims.remove(id);
    st.view_app_mode.remove(id)
}

fn effective_guest_dims(dev: &Device, saved: Option<SavedWindow>, orient_mode: &str) -> (i32, i32) {
    let mut w = if dev.screen_w > 0 { dev.screen_w } else { 780 };
    let mut h = if dev.screen_h > 0 { dev.screen_h } else { 1688 };
    let want_land = match orient_mode {
        "landscape" => true,
        "portrait" => false,
        _ => match dev.orientation.as_str() {
            "landscape" => true,
            "portrait" => false,
            _ => saved.is_some_and(|s| s.landscape),
        },
    };
    if (want_land && w < h) || (!want_land && w > h) {
        std::mem::swap(&mut w, &mut h);
    }
    (w, h)
}

fn single_phone_window(area: window::Rect, sw: i32, sh: i32, rail_w: i32) -> window::Rect {
    let (sw, sh) = if sw > 0 && sh > 0 {
        (sw, sh)
    } else {
        (780, 1688)
    };
    let avail_h = (area.h - TITLEBAR_H - 24).max(300);
    let avail_w = (area.w - rail_w - 40).max(240);
    let (w, h) = if sw > sh {
        let max_w = avail_w.min(820);
        let max_h = avail_h.min(480);
        let mut w = max_w;
        let mut h = (w as f64 * sh as f64 / sw as f64).round() as i32;
        if h > max_h {
            h = max_h;
            w = (h as f64 * sw as f64 / sh as f64).round() as i32;
        }
        (w.max(320), h.max(200))
    } else {
        let max_h = avail_h.min(780);
        let max_w = avail_w.min(440);
        let mut h = max_h.max(460.min(avail_h));
        let mut w = (h as f64 * sw as f64 / sh as f64).round() as i32;
        if w > max_w {
            w = max_w;
            h = (w as f64 * sh as f64 / sw as f64).round() as i32;
        }
        (w.max(240), h.max(320))
    };
    let x = area.x + ((area.w - (w + rail_w)) / 2).max(12);
    let y = area.y + TITLEBAR_H + ((area.h - TITLEBAR_H - h) / 2).max(8);
    window::Rect { x, y, w, h }
}

fn saved_size_usable(saved: SavedWindow, sw: i32, sh: i32, area: window::Rect) -> bool {
    if saved.w < 200 || saved.h < 180 {
        return false;
    }
    // Reject shrunken multi-window leftovers so a single device always opens at real-phone size.
    if saved.w.max(saved.h) < 560 {
        return false;
    }
    if saved.x + saved.w < area.x + 40
        || saved.x > area.x + area.w - 40
        || saved.y + saved.h < area.y + 40
        || saved.y > area.y + area.h - 40
    {
        return false;
    }
    let saved_ratio = saved.w as f64 / saved.h.max(1) as f64;
    let guest_ratio = sw.max(1) as f64 / sh.max(1) as f64;
    (saved_ratio - guest_ratio).abs() / guest_ratio <= 0.06
}

fn clamp_single_window(
    saved: SavedWindow,
    sw: i32,
    sh: i32,
    rail_w: i32,
    area: window::Rect,
) -> window::Rect {
    let max_h = (area.h - TITLEBAR_H - 16).max(240);
    let max_w = (area.w - rail_w - 24).max(220);
    let (mut w, mut h) = if sw > sh {
        let w = saved.w.clamp(360, max_w);
        let h = (w as f64 * sh as f64 / sw as f64).round() as i32;
        if h > max_h {
            (
                (max_h as f64 * sw as f64 / sh as f64).round() as i32,
                max_h,
            )
        } else {
            (w, h)
        }
    } else {
        let h = saved.h.clamp(360, max_h);
        let w = (h as f64 * sw as f64 / sh as f64).round() as i32;
        if w > max_w {
            (
                max_w,
                (max_w as f64 * sh as f64 / sw as f64).round() as i32,
            )
        } else {
            (w, h)
        }
    };
    w = w.max(200);
    h = h.max(180);
    let min_x = area.x + 8;
    let max_x = (area.x + area.w - (w + rail_w) - 8).max(min_x);
    let min_y = area.y + TITLEBAR_H + 4;
    let max_y = (area.y + area.h - h - 8).max(min_y);
    window::Rect {
        x: saved.x.clamp(min_x, max_x),
        y: saved.y.clamp(min_y, max_y),
        w,
        h,
    }
}

fn fit_inside_cell(cell: window::Rect, sw: i32, sh: i32) -> window::Rect {
    if sw <= 0 || sh <= 0 || cell.w <= 0 || cell.h <= 0 {
        return cell;
    }
    let mut w = cell.w;
    let mut h = (w as f64 * sh as f64 / sw as f64).round() as i32;
    if h > cell.h {
        h = cell.h;
        w = (h as f64 * sw as f64 / sh as f64).round() as i32;
    }
    w = w.max(140);
    h = h.max(140);
    window::Rect {
        x: cell.x + (cell.w - w) / 2,
        y: cell.y + (cell.h - h) / 2,
        w,
        h,
    }
}

fn grid_slots(
    area: window::Rect,
    cols: usize,
    rows: usize,
    count: usize,
    sw: i32,
    sh: i32,
    rail_w: i32,
) -> Vec<window::Rect> {
    let cols = cols.max(1);
    let rows = rows.max(1);
    let phone = single_phone_window(area, sw, sh, rail_w);
    let avail_w = (area.w
        - 2 * EXPOSE_EDGE
        - ((cols as i32 - 1) * EXPOSE_GAP_X)
        - (cols as i32 * rail_w))
        .max(200);
    let avail_h = (area.h
        - 2 * EXPOSE_EDGE
        - (rows as i32 * TITLEBAR_H)
        - ((rows as i32 - 1) * EXPOSE_GAP_Y))
        .max(180);
    let max_cw = (avail_w / cols as i32).min(phone.w).max(160);
    let max_ch = (avail_h / rows as i32).min(phone.h).max(140);
    let mut ch = max_ch.min((max_cw as f64 * sh as f64 / sw.max(1) as f64).round() as i32);
    let mut cw = (ch as f64 * sw as f64 / sh.max(1) as f64).round() as i32;
    if cw > max_cw {
        cw = max_cw;
        ch = (cw as f64 * sh as f64 / sw.max(1) as f64).round() as i32;
    }
    let win_w = cw + rail_w;
    let total_w = cols as i32 * win_w + (cols as i32 - 1) * EXPOSE_GAP_X;
    let total_h = rows as i32 * (ch + TITLEBAR_H) + (rows as i32 - 1) * EXPOSE_GAP_Y;
    let start_x = area.x + ((area.w - total_w) / 2).max(EXPOSE_EDGE);
    let start_top = area.y + ((area.h - total_h) / 2).max(EXPOSE_EDGE);
    let per_page = cols * rows;
    (0..count)
        .map(|i| {
            let slot = i % per_page;
            let layer = (i / per_page) as i32;
            let c = (slot % cols) as i32;
            let r = (slot / cols) as i32;
            let x = (start_x + c * (win_w + EXPOSE_GAP_X) + layer * 28)
                .clamp(area.x + 8, (area.x + area.w - win_w - 8).max(area.x + 8));
            let y = (start_top + r * (ch + TITLEBAR_H + EXPOSE_GAP_Y) + TITLEBAR_H + layer * 28)
                .clamp(area.y + TITLEBAR_H + 4, (area.y + area.h - ch - 8).max(area.y + TITLEBAR_H + 4));
            window::Rect { x, y, w: cw, h: ch }
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
struct WindowSpec {
    sw: i32,
    sh: i32,
    rail_w: i32,
}

// Packs mixed portrait and landscape phones into rows at their own natural aspect ratios.
// Keeps full real-phone size when they fit, and scales down uniformly only when needed.
fn pack_rows_expose(area: window::Rect, specs: &[WindowSpec]) -> Vec<window::Rect> {
    let n = specs.len();
    if n == 0 {
        return Vec::new();
    }
    let naturals: Vec<(f64, f64, f64)> = specs
        .iter()
        .map(|sp| {
            let p = single_phone_window(area, sp.sw, sp.sh, sp.rail_w);
            (p.w as f64, p.h as f64, sp.rail_w as f64)
        })
        .collect();
    if n == 1 {
        let p = single_phone_window(area, specs[0].sw, specs[0].sh, specs[0].rail_w);
        return vec![p];
    }

    let usable_w = (area.w - 2 * EXPOSE_EDGE).max(240) as f64;
    let usable_h = (area.h - 2 * EXPOSE_EDGE).max(200) as f64;
    let mut best_rows = 1usize;
    let mut best_scale = -1.0f64;

    for rows in 1..=n {
        let base = n / rows;
        let rem = n % rows;
        let short_rows = rows - rem;
        let mut idx = 0usize;
        let mut scale = 1.0f64;
        let mut sum_row_h = 0.0f64;

        for r in 0..rows {
            let k = if r >= short_rows { base + 1 } else { base };
            let mut sum_w = 0.0f64;
            let mut sum_rail = 0.0f64;
            let mut max_h = 0.0f64;
            for &(nw, nh, rail) in &naturals[idx..idx + k] {
                sum_w += nw;
                sum_rail += rail;
                if nh > max_h {
                    max_h = nh;
                }
            }
            let fixed_w = sum_rail + (k as f64 - 1.0) * EXPOSE_GAP_X as f64;
            let avail_row_w = usable_w - fixed_w;
            if avail_row_w < k as f64 * 120.0 {
                scale = 0.0;
                break;
            }
            scale = scale.min(avail_row_w / sum_w.max(1.0));
            sum_row_h += max_h;
            idx += k;
        }
        if scale <= 0.0 {
            continue;
        }
        let fixed_h =
            rows as f64 * TITLEBAR_H as f64 + (rows as f64 - 1.0) * EXPOSE_GAP_Y as f64;
        let avail_col_h = usable_h - fixed_h;
        if avail_col_h < rows as f64 * 110.0 {
            continue;
        }
        scale = scale.min(avail_col_h / sum_row_h.max(1.0)).min(1.0);
        if scale > best_scale {
            best_scale = scale;
            best_rows = rows;
        }
    }

    let s = if best_scale > 0.0 { best_scale } else { 0.4 };
    let base = n / best_rows;
    let rem = n % best_rows;
    let short_rows = best_rows - rem;

    let mut row_slices: Vec<(usize, usize, i32, i32)> = Vec::with_capacity(best_rows);
    let mut idx = 0usize;
    let mut total_h = 0i32;
    for r in 0..best_rows {
        let k = if r >= short_rows { base + 1 } else { base };
        let mut row_w = (k as i32 - 1) * EXPOSE_GAP_X;
        let mut row_h = 0i32;
        for &(nw, nh, rail) in &naturals[idx..idx + k] {
            let w = (nw * s).round().max(160.0) as i32;
            let h = (nh * s).round().max(140.0) as i32;
            row_w += w + rail as i32;
            row_h = row_h.max(h);
        }
        total_h += row_h + TITLEBAR_H;
        if r > 0 {
            total_h += EXPOSE_GAP_Y;
        }
        row_slices.push((idx, k, row_w, row_h));
        idx += k;
    }

    let mut cur_top = area.y + ((area.h - total_h) / 2).max(EXPOSE_EDGE);
    let mut out = Vec::with_capacity(n);
    for (start, k, row_w, row_h) in row_slices {
        let mut cur_x = area.x + ((area.w - row_w) / 2).max(EXPOSE_EDGE);
        for &(nw, nh, rail) in &naturals[start..start + k] {
            let w = (nw * s).round().max(160.0) as i32;
            let h = (nh * s).round().max(140.0) as i32;
            let win_w = w + rail as i32;
            let x = cur_x.clamp(area.x + 8, (area.x + area.w - win_w - 8).max(area.x + 8));
            let y_off = (row_h - h) / 2;
            let y = (cur_top + TITLEBAR_H + y_off).clamp(
                area.y + TITLEBAR_H + 4,
                (area.y + area.h - h - 8).max(area.y + TITLEBAR_H + 4),
            );
            out.push(window::Rect { x, y, w, h });
            cur_x += win_w + EXPOSE_GAP_X;
        }
        cur_top += row_h + TITLEBAR_H + EXPOSE_GAP_Y;
    }
    out
}

fn compute_expose_slots_locked(
    st: &DriverState,
    area: window::Rect,
    app_mode: bool,
) -> Vec<(String, window::Rect)> {
    compute_layout_slots_locked(st, area, "expose", app_mode)
}

fn compute_layout_slots_locked(
    st: &DriverState,
    area: window::Rect,
    layout: &str,
    app_mode: bool,
) -> Vec<(String, window::Rect)> {
    let ids = view_ids_in_group_locked(st, app_mode);
    if ids.is_empty() {
        return Vec::new();
    }
    let specs: Vec<WindowSpec> = ids
        .iter()
        .map(|id| {
            let (sw, sh) = st.view_dims.get(id).copied().unwrap_or((780, 1688));
            let rail_w = if app_mode { 0 } else { WINDOW_RAIL_W };
            WindowSpec { sw, sh, rail_w }
        })
        .collect();
    if ids.len() == 1 || (layout != "row" && layout != "grid" && layout != "grid2x2") {
        let rects = pack_rows_expose(area, &specs);
        return ids.into_iter().zip(rects).collect();
    }

    let n = ids.len();
    let max_rail_w = specs.iter().map(|s| s.rail_w).max().unwrap_or(0);
    let (base_w, base_h) = (specs[0].sw, specs[0].sh);
    let slots = match layout {
        "row" => grid_slots(area, n, 1, n, base_w, base_h, max_rail_w),
        _ => {
            let rows = if n <= 2 { 1 } else if n <= 8 { 2 } else { 3 };
            let cols = n.div_ceil(rows);
            grid_slots(area, cols, rows, n, base_w, base_h, max_rail_w)
        }
    };
    ids.into_iter()
        .zip(slots)
        .enumerate()
        .map(|(i, (id, cell))| (id, fit_inside_cell(cell, specs[i].sw, specs[i].sh)))
        .collect()
}

fn arrange_open_views_with_layout_locked(
    st: &DriverState,
    area: window::Rect,
    layout: &str,
    app_mode: bool,
) -> Vec<(Arc<ViewIpc>, window::Rect)> {
    compute_layout_slots_locked(st, area, layout, app_mode)
        .into_iter()
        .filter_map(|(id, rect)| {
            let ipc = st.procs.get(&id).and_then(|p| p.ipc.clone())?;
            Some((ipc, rect))
        })
        .collect()
}

fn rearrange_open_views_locked(
    st: &mut DriverState,
    app_mode: bool,
) -> Vec<(Arc<ViewIpc>, window::Rect)> {
    if view_ids_in_group_locked(st, app_mode).is_empty() {
        return Vec::new();
    }
    let area = cached_work_area_locked(st);
    arrange_open_views_with_layout_locked(st, area, "expose", app_mode)
}

fn send_view_frames(moves: &[(Arc<ViewIpc>, window::Rect)], auto: bool) {
    for (ipc, rect) in moves {
        ipc.send_json(json!({
            "cmd": "set-frame",
            "x": rect.x,
            "y": rect.y,
            "w": rect.w,
            "h": rect.h,
            "auto": auto,
        }));
    }
}

pub const CUTTLEFISH_BUILD: &str = "a12-20261222";
const CUTTLEFISH_ARM64_URL: &str = "https://github.com/D0bby999/anyprofile/releases/download/engine-anyandroid-a12-20261222/aosp_cf_arm64_only_phone-img-a12-20261222.zip";
const CUTTLEFISH_ARM64_SHA256: &str =
    "04c17b31ae8980d9f0e1e19cd2f3cad278c582091e7cde97d03d2b548e0edffa";
const CUTTLEFISH_AMD64_URL: &str = "https://github.com/D0bby999/anyprofile/releases/download/engine-anyandroid-a12-20261222/aosp_cf_x86_64_phone-img-a12-20261222.zip";
const CUTTLEFISH_AMD64_SHA256: &str =
    "63153f8f2a0ab0b189f392f42a56fa6f8a69351c78736aa263069f226a53ecff";
const IMAGE_MIN_FREE_BYTES: i64 = 4 * 1024 * 1024 * 1024;

#[derive(Debug, Clone)]
pub struct RuntimePackage {
    pub version: String,
    pub url: String,
    pub sha256: String,
}

impl AvoDriver {
    /// Downloads, SHA-256 verifies, and installs the AVO engine runtime and Cuttlefish Android image.
    pub async fn install_runtime_and_image<F>(
        &self,
        runtime: Option<RuntimePackage>,
        progress: F,
    ) -> Result<(), String>
    where
        F: Fn(&str, u64, u64) + Send + Sync,
    {
        if !self.running_devices().is_empty() {
            return Err("stop all running mobile devices before installing the runtime".into());
        }
        let root = std::env::var("ANYPROFILE_AVO_DIR")
            .ok()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(|| self.dirs.mobile().join("avo"));
        fs::create_dir_all(&root).map_err(|e| format!("create avo dir: {e}"))?;

        let cur = self.runtime();
        let need_engine = match (&cur, &runtime) {
            (None, _) => true,
            (Some(rt), Some(pkg)) => !pkg.version.is_empty() && rt.engine_version != pkg.version,
            (Some(_), None) => false,
        };
        if need_engine {
            let pkg = runtime.ok_or_else(|| {
                "the Mobile runtime is not published for this computer yet".to_string()
            })?;
            let eng_dir = root.join("engine");
            let staging = root.join(format!(".staging-engine-{}", std::process::id()));
            let _ = fs::remove_dir_all(&staging);
            fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
            let archive = staging.join("engine.zip");
            let res = async {
                download_verified_zip(&pkg.url, &pkg.sha256, &archive, |d, t| {
                    progress("anymobile-avo", d, t);
                })
                .await?;
                let tree = staging.join("tree");
                let a = archive.clone();
                let tr = tree.clone();
                tokio::task::spawn_blocking(move || extract_zip_safe(&a, &tr))
                    .await
                    .map_err(|e| format!("extract runtime: {e}"))??;
                let _ = fs::remove_file(&archive);
                fs::write(tree.join("VERSION"), format!("{}\n", pkg.version))
                    .map_err(|e| e.to_string())?;
                mark_bins_executable(&tree);
                let backup = root.join(format!(".engine-old-{}", std::process::id()));
                let _ = fs::remove_dir_all(&backup);
                if eng_dir.exists() {
                    fs::rename(&eng_dir, &backup).map_err(|e| format!("backup old engine: {e}"))?;
                }
                if let Err(e) = fs::rename(&tree, &eng_dir) {
                    if backup.exists() {
                        let _ = fs::rename(&backup, &eng_dir);
                    }
                    return Err(format!("activate new engine: {e}"));
                }
                let _ = fs::remove_dir_all(&backup);
                Ok(())
            }
            .await;
            let _ = fs::remove_dir_all(&staging);
            res?;
        }

        let image_root = root.join("image");
        let dst = image_root.join(CUTTLEFISH_BUILD);
        let cur_ptr = image_root.join("current");
        let has_image = dst.join("super.img").exists() || dst.join("super-gms.img").exists();
        if !has_image {
            fs::create_dir_all(&image_root).map_err(|e| e.to_string())?;
            if let Ok(free) = sys::free_bytes(&image_root)
                && free < IMAGE_MIN_FREE_BYTES
            {
                return Err("free at least 4 GB of disk space to download Android".into());
            }
            let (img_url, img_sha) = match std::env::consts::ARCH {
                "aarch64" => (CUTTLEFISH_ARM64_URL, CUTTLEFISH_ARM64_SHA256),
                "x86_64" => (CUTTLEFISH_AMD64_URL, CUTTLEFISH_AMD64_SHA256),
                other => return Err(format!("unsupported AnyMobile architecture: {other}")),
            };
            let staging = image_root.join(format!(".staging-img-{}", std::process::id()));
            let _ = fs::remove_dir_all(&staging);
            fs::create_dir_all(&staging).map_err(|e| e.to_string())?;
            let archive = staging.join("image.zip");
            let res: Result<(), String> = async {
                download_verified_zip(img_url, img_sha, &archive, |d, t| {
                    progress("anymobile-avo-image", d, t);
                })
                .await?;
                let tree = staging.join("tree");
                let a = archive.clone();
                let tr = tree.clone();
                tokio::task::spawn_blocking(move || extract_zip_safe(&a, &tr))
                    .await
                    .map_err(|e| format!("extract Android image: {e}"))??;
                let _ = fs::remove_file(&archive);
                if !tree.join("super.img").exists() && !tree.join("super-gms.img").exists() {
                    return Err("extracted Android image is missing super.img".into());
                }
                let _ = fs::remove_dir_all(&dst);
                fs::rename(&tree, &dst).map_err(|e| format!("activate Android image: {e}"))?;
                let tmp_ptr = staging.join("current");
                fs::write(&tmp_ptr, format!("{CUTTLEFISH_BUILD}\n"))
                    .map_err(|e| e.to_string())?;
                fs::rename(&tmp_ptr, &cur_ptr).map_err(|e| e.to_string())?;
                Ok(())
            }
            .await;
            let _ = fs::remove_dir_all(&staging);
            res?;
        }
        Ok(())
    }
}

async fn download_verified_zip<F>(
    url: &str,
    expected_sha256: &str,
    dst: &Path,
    on_progress: F,
) -> Result<(), String>
where
    F: Fn(u64, u64),
{
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(1800))
        .build()
        .map_err(|e| format!("http client: {e}"))?;
    let resp = client
        .get(url)
        .send()
        .await
        .map_err(|e| format!("download {url}: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("download {url}: HTTP {}", resp.status()));
    }
    let total = resp.content_length().unwrap_or(0);
    let mut out = fs::File::create(dst).map_err(|e| format!("create {}: {e}", dst.display()))?;
    let mut hasher = Sha256::new();
    let mut done: u64 = 0;
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("download stream error: {e}"))?;
        use std::io::Write as _;
        out.write_all(&bytes).map_err(|e| e.to_string())?;
        hasher.update(&bytes);
        done += bytes.len() as u64;
        on_progress(done, total);
    }
    use std::io::Write as _;
    out.flush().map_err(|e| e.to_string())?;
    drop(out);

    let mut got = String::with_capacity(64);
    for b in hasher.finalize() {
        use std::fmt::Write as _;
        let _ = write!(&mut got, "{b:02x}");
    }
    if !expected_sha256.is_empty() && !got.eq_ignore_ascii_case(expected_sha256) {
        let _ = fs::remove_file(dst);
        return Err(format!(
            "SHA-256 mismatch: expected {expected_sha256}, got {got}"
        ));
    }
    Ok(())
}

fn extract_zip_safe(archive: &Path, dst: &Path) -> Result<(), String> {
    fs::create_dir_all(dst).map_err(|e| e.to_string())?;
    let f = fs::File::open(archive).map_err(|e| e.to_string())?;
    let mut zr = zip::ZipArchive::new(f).map_err(|e| format!("invalid zip: {e}"))?;
    for i in 0..zr.len() {
        let mut entry = zr.by_index(i).map_err(|e| e.to_string())?;
        let Some(rel) = entry.enclosed_name() else {
            return Err(format!("unsafe zip path: {}", entry.name()));
        };
        let out_path = dst.join(rel);
        if entry.is_dir() {
            fs::create_dir_all(&out_path).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let mut out = fs::File::create(&out_path).map_err(|e| e.to_string())?;
        std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        if let Some(mode) = entry.unix_mode() {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&out_path, fs::Permissions::from_mode(mode & 0o777));
        }
    }
    Ok(())
}

fn mark_bins_executable(tree: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(rd) = fs::read_dir(tree.join("bin")) {
            for ent in rd.flatten() {
                let p = ent.path();
                if p.is_file() {
                    let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o755));
                }
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = tree;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct StaleInstallSession {
    id: u64,
    sealed: bool,
    stage_dir: String,
}

fn parse_stale_install_sessions(dumpsys_text: &str) -> Vec<StaleInstallSession> {
    let mut in_active = !dumpsys_text.contains("Active install sessions:");
    let mut cur_id: Option<u64> = None;
    let mut committed = false;
    let mut destroyed = false;
    let mut sealed = false;
    let mut stage_dir = String::new();
    let mut out = Vec::new();

    let flush = |out: &mut Vec<StaleInstallSession>,
                 id: &mut Option<u64>,
                 committed: bool,
                 destroyed: bool,
                 sealed: bool,
                 stage_dir: &mut String| {
        if let Some(sid) = id.take() {
            if !committed && !destroyed && (sealed || !stage_dir.is_empty()) {
                out.push(StaleInstallSession {
                    id: sid,
                    sealed,
                    stage_dir: std::mem::take(stage_dir),
                });
            } else {
                stage_dir.clear();
            }
        }
    };

    for raw in dumpsys_text.lines() {
        let line = raw.trim();
        if line.starts_with("Active install sessions:") {
            in_active = true;
            continue;
        }
        if in_active
            && (line.starts_with("Finalized install sessions:")
                || line.starts_with("Historical install sessions:")
                || line.starts_with("Legacy install sessions:"))
        {
            flush(&mut out, &mut cur_id, committed, destroyed, sealed, &mut stage_dir);
            break;
        }
        if !in_active {
            continue;
        }
        if let Some(rest) = line.strip_prefix("Session ")
            && let Some(id_str) = rest.strip_suffix(':')
            && let Ok(sid) = id_str.trim().parse::<u64>()
        {
            flush(&mut out, &mut cur_id, committed, destroyed, sealed, &mut stage_dir);
            cur_id = Some(sid);
            committed = false;
            destroyed = false;
            sealed = false;
            stage_dir.clear();
            continue;
        }
        if cur_id.is_none() {
            continue;
        }
        for tok in line.split_whitespace() {
            if tok == "mCommitted=true" {
                committed = true;
            } else if tok == "mDestroyed=true" {
                destroyed = true;
            } else if tok == "mSealed=true" {
                sealed = true;
            } else if let Some(dir) = tok.strip_prefix("stageDir=")
                && dir != "null"
                && dir.starts_with("/data/app/")
                && dir
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '/' | '.' | '_' | '-'))
            {
                stage_dir = dir.to_string();
            }
        }
    }
    flush(&mut out, &mut cur_id, committed, destroyed, sealed, &mut stage_dir);
    out
}

fn parse_package_version_code(dumpsys_pkg: &str) -> Option<u32> {
    let mut best: Option<u32> = None;
    for tok in dumpsys_pkg.split_whitespace() {
        if let Some(rest) = tok.strip_prefix("versionCode=") {
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(v) = digits.parse::<u32>() {
                best = Some(best.map_or(v, |prev| prev.max(v)));
            }
        }
    }
    best
}

async fn cleanup_stale_install_sessions(adb: &Adb) {
    let Ok(out) = adb
        .shell(
            "dumpsys package | sed -n '/^Active install sessions:/,/^Finalized install sessions:/p'",
            Duration::from_secs(8),
        )
        .await
    else {
        return;
    };
    let sessions = parse_stale_install_sessions(&out);
    if sessions.is_empty() {
        return;
    }
    let mut cmds = Vec::with_capacity(sessions.len());
    for s in sessions {
        if s.sealed {
            cmds.push(format!("pm install-abandon {} >/dev/null 2>&1 || true", s.id));
        } else if !s.stage_dir.is_empty() {
            cmds.push(format!(
                "[ ! -d '{}' ] && pm install-abandon {} >/dev/null 2>&1 || true",
                s.stage_dir, s.id
            ));
        }
    }
    if cmds.is_empty() {
        return;
    }
    let joined = cmds.join("; ");
    let _ = adb
        .shell(&format!("su 0 sh -c \"{joined}\""), Duration::from_secs(10))
        .await;
}

async fn ensure_anyhome_installed(adb: &Adb) {
    if ANYHOME_APK.is_empty() {
        return;
    }
    let cur_ver = adb
        .shell(
            &format!("dumpsys package {ANYHOME_PKG} | grep -m1 'versionCode='"),
            Duration::from_secs(6),
        )
        .await
        .ok()
        .and_then(|s| parse_package_version_code(&s));
    if cur_ver.is_some_and(|v| v >= ANYHOME_VERSION_CODE) {
        return;
    }
    let tmp = std::env::temp_dir().join(format!(
        "anyhome-{}-{}.apk",
        std::process::id(),
        adb.serial.replace(':', "_")
    ));
    if fs::write(&tmp, ANYHOME_APK).is_err() {
        return;
    }
    let install_ok = adb.install(&tmp).await.is_ok();
    let _ = fs::remove_file(&tmp);
    if install_ok && cur_ver.is_none() {
        let set_home = format!(
            "cmd role add-role-holder --user 0 android.app.role.HOME {ANYHOME_PKG} >/dev/null 2>&1 || true; \
             cmd package set-home-activity {ANYHOME_PKG}/.MainActivity >/dev/null 2>&1 || true; \
             input keyevent KEYCODE_HOME >/dev/null 2>&1 || true"
        );
        let _ = adb
            .shell(&format!("su 0 sh -c '{set_home}'"), Duration::from_secs(10))
            .await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn stop_cancels_only_selected_pending_boot_then_stop_all_cancels_rest() {
        let dir = tempfile::tempdir().unwrap();
        let driver = AvoDriver::new(Dirs::new(dir.path()));
        let (a, first) = watch::channel(false);
        let (b, second) = watch::channel(false);
        driver.state.lock().unwrap().starting.extend([("a".into(), a), ("b".into(), b)]);
        driver.stop("a").await.unwrap();
        assert!(*first.borrow());
        assert!(!*second.borrow());
        driver.stop_all().await;
        assert!(*second.borrow());
    }

    #[test]
    fn host_pressure_uses_separate_entry_and_recovery_thresholds() {
        assert!(host_under_pressure(false, 85.0, 8192));
        assert!(!host_under_pressure(false, 75.0, 8192));
        assert!(host_under_pressure(true, 75.0, 8192));
        assert!(host_under_pressure(false, 40.0, 2047));
        assert!(host_under_pressure(true, 40.0, 2500));
        assert!(!host_under_pressure(true, 65.0, 3072));
        assert_eq!(desired_balloon_mib(3072, 512, 8, 8192, false, true), 256);
    }

    #[test]
    fn balloon_governor_ramp_and_focus_deflate() {
        assert_eq!(desired_balloon_mib(3072, 0, 5, 3000, true, true), 0);
        assert_eq!(desired_balloon_mib(3072, 0, 5, 3000, false, false), 0);
        assert_eq!(desired_balloon_mib(3072, 0, 5, 3000, false, true), 256);
        assert_eq!(desired_balloon_mib(3072, 768, 5, 3000, false, true), 1024);
        assert_eq!(desired_balloon_mib(3072, 1024, 5, 3000, false, true), 1024);
    }

    #[test]
    fn balloon_preserves_two_gib_for_android_app_launches() {
        assert_eq!(desired_balloon_mib(2048, 0, 5, 2500, false, true), 0);
        assert_eq!(desired_balloon_mib(2048, 256, 5, 1500, false, true), 0);
        assert_eq!(desired_balloon_mib(2304, 256, 5, 1500, false, true), 256);
    }

    #[test]
    fn launch_spec_enables_dex2oat64_and_afk_props() {
        let dev = Device {
            id: "d1".into(),
            preset: "afk".into(),
            apk_package: "com.igg.android.lordsmobile".into(),
            ..Default::default()
        };
        let spec = build_launch_spec(&dev, true);
        assert!(spec.properties_text.contains("config.disable_bluetooth=true"));
        assert!(spec.properties_text.contains("dalvik.vm.dex2oat64.enabled=true"));
        assert!(spec.properties_text.contains("pm.dexopt.bg-dexopt=skip"));
        assert!(spec.properties_text.contains("persist.sys.sf.disable_blurs=1"));
    }

    #[test]
    fn reuse_view_requires_live_process_and_open_ipc() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let ipc = ViewIpc {
            path: PathBuf::new(),
            tx,
            stop_tx: watch::channel(false).0,
        };
        let pid = std::process::id() as i32;
        assert!(!ipc.reveal(0));
        assert!(ipc.reveal(pid));
        let cmd: serde_json::Value = serde_json::from_str(&rx.try_recv().unwrap()).unwrap();
        assert_eq!(cmd, json!({"cmd": "set-visible", "visible": true}));
        drop(rx);
        assert!(!ipc.reveal(pid));
    }

    #[test]
    fn focus_only_updates_changed_volumes_and_coalesces_rapid_switches() {
        let mut states: [VolumeState; 8] = Default::default();
        let mut focus = |id| {
            let mut changes = 0;
            for (i, state) in states.iter_mut().enumerate() {
                if state.request(i != id) {
                    changes += 1;
                    assert_eq!(state.complete(i != id, true), None);
                }
            }
            changes
        };
        assert_eq!(focus(0), 8);
        assert_eq!(focus(0), 0);
        assert_eq!(focus(1), 2);
        let state = &mut states[1];
        assert!(state.request(true));
        assert!(state.request(false));
        assert_eq!(state.complete(true, true), Some(false));
        assert_eq!(state.complete(false, false), None);
        assert!(state.request(false));
    }

    #[test]
    fn per_vm_afk_and_multi_vm_fps_limits() {
        let st = DriverState {
            procs: HashMap::new(),
            starting: HashMap::new(),
            metrics: HashMap::new(),
            perf_mode: "normal".into(),
            focus_audio: false,
            focused_id: String::new(),
            keep_running: HashMap::new(),
            user_muted: HashMap::new(),
            badges: HashMap::new(),
            orient_modes: HashMap::new(),
            sync_roles: HashMap::new(),
            balloon_gov_running: false,
            host_busy: false,
            windows_hidden: false,
            hotkeys_enabled: true,
            view_order: Vec::new(),
            view_dims: HashMap::new(),
            view_app_mode: HashMap::new(),
            work_area: None,
        };
        assert_eq!(
            fps_limits_locked(&st, "none"),
            FpsLimits {
                fg: 0,
                bg: 15,
                hidden: 1,
                afk: false
            }
        );
    }

    #[test]
    fn single_phone_window_is_phone_sized_and_aspect_locked() {
        let area = window::Rect {
            x: 0,
            y: 30,
            w: 1440,
            h: 780,
        };
        let port = single_phone_window(area, 480, 854, 0);
        assert!(port.h >= 700, "portrait phone height should be phone-sized: {port:?}");
        let port_ratio = port.w as f64 / port.h as f64;
        assert!((port_ratio - 480.0 / 854.0).abs() < 0.01);

        let land = single_phone_window(area, 854, 480, 0);
        assert!(land.w >= 780, "landscape phone width should be phone-sized: {land:?}");
        let land_ratio = land.w as f64 / land.h as f64;
        assert!((land_ratio - 854.0 / 480.0).abs() < 0.01);

        // Default APK (rail_w = 0) and default Mobile (rail_w = WINDOW_RAIL_W) open at identical viewport size.
        let def_mob = single_phone_window(area, 780, 1688, WINDOW_RAIL_W);
        let def_apk = single_phone_window(area, 780, 1688, 0);
        assert_eq!((def_apk.w, def_apk.h), (def_mob.w, def_mob.h));

        // Stale multi-window tiled 452x254 must not stay tiny when opened alone.
        let stale = SavedWindow {
            x: 100,
            y: 100,
            w: 452,
            h: 254,
            landscape: true,
            ..Default::default()
        };
        assert!(!saved_size_usable(stale, 854, 480, area));
    }

    #[test]
    fn multi_window_expose_scales_down_and_preserves_exact_aspect() {
        let area = window::Rect {
            x: 0,
            y: 30,
            w: 1440,
            h: 780,
        };
        let single = single_phone_window(area, 854, 480, 0);
        let five_specs = vec![
            WindowSpec {
                sw: 854,
                sh: 480,
                rail_w: 0,
            };
            5
        ];
        let five = pack_rows_expose(area, &five_specs);
        assert_eq!(five.len(), 5);
        assert!(five[0].w < single.w, "5 windows must scale smaller than single phone");
        for r in &five {
            let ratio = r.w as f64 / r.h as f64;
            assert!((ratio - 854.0 / 480.0).abs() < 0.02, "exact 16:9 ratio: {r:?}");
            assert!(r.x >= area.x && r.x + r.w <= area.x + area.w);
            assert!(r.y >= area.y + TITLEBAR_H && r.y + r.h <= area.y + area.h);
        }
        // Mixed 1 landscape + 1 portrait must both stay near full phone size without cramming.
        let mixed = pack_rows_expose(
            area,
            &[
                WindowSpec {
                    sw: 854,
                    sh: 480,
                    rail_w: 0,
                },
                WindowSpec {
                    sw: 780,
                    sh: 1688,
                    rail_w: WINDOW_RAIL_W,
                },
            ],
        );
        assert!(mixed[0].w >= 760, "landscape stays phone-sized beside portrait: {:?}", mixed[0]);
        assert!(mixed[1].h >= 680, "portrait stays phone-sized beside landscape: {:?}", mixed[1]);
        assert!(mixed[0].x + mixed[0].w < mixed[1].x, "no horizontal overlap: {mixed:?}");
    }

    #[test]
    fn parse_stale_install_sessions_detects_skip0rbuy_orphan_and_ignores_committed() {
        let dump = "\
Active install sessions:
  Session 1383433911:
    userId=0 mOriginalInstallerUid=10055 mOriginalInstallerPackageName=com.android.vending
    committedMillis=0 stageDir=/data/app/vmdl1383433911.tmp stageCid=null
    appPackageName=com.zhiliaoapp.musically
    mCommitted=false mSealed=true mDestroyed=false
  Session 1383433912:
    stageDir=/data/app/vmdl1383433912.tmp
    mCommitted=true mSealed=true mDestroyed=false
  Session 1383433913:
    stageDir=/data/app/vmdl1383433913.tmp
    mCommitted=false mSealed=false mDestroyed=false
  Session 1383433914:
    stageDir=/data/app/vmdl1383433914.tmp
    mCommitted=false mSealed=true mDestroyed=true
Finalized install sessions:
  Session 999999:
    mCommitted=false mSealed=true mDestroyed=false
";
        let got = parse_stale_install_sessions(dump);
        assert_eq!(
            got,
            vec![
                StaleInstallSession {
                    id: 1383433911,
                    sealed: true,
                    stage_dir: "/data/app/vmdl1383433911.tmp".into(),
                },
                StaleInstallSession {
                    id: 1383433913,
                    sealed: false,
                    stage_dir: "/data/app/vmdl1383433913.tmp".into(),
                },
            ]
        );
    }

    #[test]
    fn anyhome_apk_embedded_and_version_code_parsed() {
        assert!(ANYHOME_APK.len() > 4096);
        assert_eq!(&ANYHOME_APK[0..4], b"PK\x03\x04");
        assert_eq!(
            parse_package_version_code("    versionCode=2 minSdk=31 targetSdk=31\n"),
            Some(2)
        );
        assert_eq!(
            parse_package_version_code("    versionCode=3 minSdk=31 targetSdk=31\n"),
            Some(3)
        );
        assert_eq!(parse_package_version_code(""), None);
    }

    #[test]
    fn mobile_and_apk_windows_are_arranged_separately() {
        let area = window::Rect {
            x: 0,
            y: 30,
            w: 1440,
            h: 780,
        };
        let mut st = DriverState {
            procs: HashMap::new(),
            starting: HashMap::new(),
            metrics: HashMap::new(),
            perf_mode: "normal".into(),
            focus_audio: false,
            focused_id: String::new(),
            keep_running: HashMap::new(),
            user_muted: HashMap::new(),
            badges: HashMap::new(),
            orient_modes: HashMap::new(),
            sync_roles: HashMap::new(),
            balloon_gov_running: false,
            host_busy: false,
            windows_hidden: false,
            hotkeys_enabled: true,
            view_order: vec![
                "mob-1".into(),
                "apk-1".into(),
                "mob-2".into(),
                "apk-2".into(),
            ],
            view_dims: HashMap::from([
                ("mob-1".into(), (780, 1688)),
                ("mob-2".into(), (780, 1688)),
                ("apk-1".into(), (854, 480)),
                ("apk-2".into(), (854, 480)),
            ]),
            view_app_mode: HashMap::from([
                ("mob-1".into(), false),
                ("mob-2".into(), false),
                ("apk-1".into(), true),
                ("apk-2".into(), true),
            ]),
            work_area: Some(area),
        };

        let mobile_row = compute_layout_slots_locked(&st, area, "row", false);
        let mobile_ids: Vec<&str> = mobile_row.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(mobile_ids, vec!["mob-1", "mob-2"]);

        let apk_expose = compute_expose_slots_locked(&st, area, true);
        let apk_ids: Vec<&str> = apk_expose.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(apk_ids, vec!["apk-1", "apk-2"]);

        // Removing an APK view returns its group (true) and leaves both mobile views intact.
        assert_eq!(remove_view_state_locked(&mut st, "apk-1"), Some(true));
        assert_eq!(remove_view_state_locked(&mut st, "missing"), None);
        assert_eq!(view_ids_in_group_locked(&st, false), vec!["mob-1", "mob-2"]);
        assert_eq!(view_ids_in_group_locked(&st, true), vec!["apk-2"]);

        // A single remaining APK window uses full single-phone size even with 2 mobile windows open.
        let single_apk = compute_expose_slots_locked(&st, area, true);
        assert_eq!(single_apk.len(), 1);
        assert_eq!(single_apk[0].1, single_phone_window(area, 854, 480, 0));
    }

    #[test]
    fn device_is_apk_distinguishes_mobile_accounts_and_apk_host() {
        let mobile = storage_core::store::MobileDevice {
            id: "m1".into(),
            ..Default::default()
        };
        assert!(!Device::from(&mobile).is_apk());

        let apk_acc = storage_core::store::MobileDevice {
            id: "a1".into(),
            apk_package: "com.example.game".into(),
            ..Default::default()
        };
        assert!(Device::from(&apk_acc).is_apk());

        let apk_host = storage_core::store::MobileDevice {
            id: "h1".into(),
            notes: crate::types::APK_HOST_NOTES.into(),
            ..Default::default()
        };
        assert!(Device::from(&apk_host).is_apk());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn wait_control_socket_waits_for_listener_and_detects_early_exit() {
        let tmp = std::env::temp_dir().join(format!("ap-ctrl-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).unwrap();
        let sock = tmp.join("control.sock");

        let mut exited_child = Command::new("sh").args(["-c", "exit 1"]).spawn().unwrap();
        let err = wait_control_socket(&sock, &mut exited_child, Duration::from_secs(2))
            .await
            .unwrap_err();
        assert!(err.contains("exited"), "unexpected err: {err}");

        let sock_bg = sock.clone();
        let bind_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(80)).await;
            UnixListener::bind(&sock_bg).unwrap()
        });
        let mut sleeper = Command::new("sh").args(["-c", "sleep 5"]).spawn().unwrap();
        let timeout = wait_control_socket(&sock, &mut sleeper, Duration::ZERO).await;
        let res = wait_control_socket(&sock, &mut sleeper, Duration::from_secs(2)).await;
        let _ = sleeper.kill();
        let _ = sleeper.wait();
        let _listener = bind_task.await.unwrap();
        let _ = fs::remove_dir_all(&tmp);
        assert!(timeout.unwrap_err().contains("socket exists: false"));
        assert!(res.is_ok(), "expected control socket ready, got {res:?}");
    }

    #[test]
    fn extract_zip_safe_blocks_zip_slip_and_extracts_valid_entries() {
        use std::io::Write as _;
        use zip::write::SimpleFileOptions;

        let td = tempfile::tempdir().unwrap();
        let good_zip = td.path().join("good.zip");
        {
            let mut zw = zip::ZipWriter::new(fs::File::create(&good_zip).unwrap());
            zw.start_file("bin/anyprofile-vmm", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"vmm").unwrap();
            zw.finish().unwrap();
        }
        let out = td.path().join("out");
        extract_zip_safe(&good_zip, &out).unwrap();
        assert_eq!(fs::read(out.join("bin/anyprofile-vmm")).unwrap(), b"vmm");

        let bad_zip = td.path().join("bad.zip");
        {
            let mut zw = zip::ZipWriter::new(fs::File::create(&bad_zip).unwrap());
            zw.start_file("../escape.txt", SimpleFileOptions::default())
                .unwrap();
            zw.write_all(b"nope").unwrap();
            zw.finish().unwrap();
        }
        assert!(extract_zip_safe(&bad_zip, &td.path().join("out2")).is_err());
    }
}
