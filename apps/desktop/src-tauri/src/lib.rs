// SPDX-License-Identifier: AGPL-3.0-or-later

mod rpc;
mod smoke;
mod tray;

use std::collections::HashMap;
use std::process::Child;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use api_server::ApiServer;
use core_service::CoreService;
use mobile_engine::types::Device;
use native_bridge::{SystemKeychain, process};
use serde_json::json;
use storage_core::secrets::{MemorySecretStore, SecretStore};
use storage_core::store::ProfileFilter;
use storage_core::{Dirs, Store, Vault};
use tauri::{Emitter, Manager, RunEvent, WindowEvent};

pub struct AppState {
    pub svc: Arc<CoreService>,
    pub api: Mutex<Option<ApiServer>>,
    pub api_error: Mutex<String>,
    pub api_reconfig: tokio::sync::Mutex<()>,
    pub startup_error: String,
    pub db_read_only: bool,
    pub smoke_mode: bool,
    pub smoke_page: Option<String>,
    pub smoke_screenshot: Option<String>,
    pub smoke_done: AtomicBool,
    pub smoke_passed: AtomicBool,
    pub quitting: AtomicBool,
    pub recording_video: Mutex<HashMap<String, (Child, String)>>,
    pub picked_backup: Mutex<Option<std::path::PathBuf>>,
}

impl AppState {
    pub fn smoke_exit_code(&self) -> i32 {
        if self.smoke_passed.load(Ordering::SeqCst) {
            0
        } else {
            1
        }
    }
}

fn parse_cli_flags() -> (bool, Option<String>, Option<String>, Option<String>) {
    let mut smoke_mode = false;
    let mut smoke_page = None;
    let mut screenshot = None;
    let mut launch_apk = None;
    let mut iter = std::env::args().skip(1);
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "--smoke-test" => smoke_mode = true,
            "--smoke-page" => {
                if let Some(p) = iter.next() {
                    smoke_page = Some(p);
                }
            }
            "--screenshot" => {
                if let Some(p) = iter.next() {
                    screenshot = Some(p);
                }
            }
            "--launch-apk" => {
                if let Some(pkg) = iter.next() {
                    launch_apk = Some(pkg);
                }
            }
            _ => {}
        }
    }
    (smoke_mode, smoke_page, screenshot, launch_apk)
}

#[cfg(unix)]
fn try_forward_to_existing_instance(dirs: &Dirs, launch_apk: Option<&str>) -> bool {
    use std::io::Write;
    use std::os::unix::net::UnixStream;
    let sock = dirs.root.join("anyprofile.ipc");
    if let Ok(mut stream) = UnixStream::connect(&sock) {
        let cmd = match launch_apk {
            Some(pkg) if !pkg.is_empty() => format!("launch-apk:{pkg}\n"),
            _ => "focus\n".to_string(),
        };
        let _ = stream.write_all(cmd.as_bytes());
        return true;
    }
    false
}

#[cfg(not(unix))]
fn try_forward_to_existing_instance(dirs: &Dirs, launch_apk: Option<&str>) -> bool {
    use std::io::{BufRead, BufReader, Write};
    use std::net::{SocketAddr, TcpStream};

    let sock_file = dirs.root.join("anyprofile.ipc");
    let Ok(raw) = std::fs::read_to_string(&sock_file) else {
        return false;
    };
    let Some((port_str, nonce)) = raw.trim().split_once(':') else {
        return false;
    };
    let Ok(port) = port_str.parse::<u16>() else {
        return false;
    };
    let addr = SocketAddr::from(([127, 0, 0, 1], port));
    let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(500)) else {
        return false;
    };
    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let _ = stream.set_write_timeout(Some(Duration::from_millis(500)));
    let cmd = match launch_apk {
        Some(pkg) if !pkg.is_empty() => format!("{nonce} launch-apk:{pkg}\n"),
        _ => format!("{nonce} focus\n"),
    };
    if stream.write_all(cmd.as_bytes()).is_err() {
        return false;
    }
    let mut reply = String::new();
    let mut br = BufReader::new(stream);
    br.read_line(&mut reply).is_ok() && reply.trim() == "ok"
}

#[cfg(unix)]
fn spawn_single_instance_listener(
    dirs: &Dirs,
    handle: tauri::AppHandle,
    svc: Arc<CoreService>,
) {
    use tokio::io::{AsyncBufReadExt, BufReader};
    use tokio::net::UnixListener;

    let sock = dirs.root.join("anyprofile.ipc");
    // Bind inside Tauri's Tokio runtime; setup() runs on the main thread outside any reactor.
    tauri::async_runtime::spawn(async move {
        let _ = std::fs::remove_file(&sock);
        let Ok(ln) = UnixListener::bind(&sock) else {
            return;
        };
        while let Ok((stream, _)) = ln.accept().await {
            let mut br = BufReader::new(stream);
            let mut line = String::new();
            if br.read_line(&mut line).await.is_ok() {
                let cmd = line.trim();
                if let Some(pkg) = cmd.strip_prefix("launch-apk:") {
                    let s = Arc::clone(&svc);
                    let pkg = pkg.to_string();
                    tauri::async_runtime::spawn(async move {
                        let _ = s.launch_apk(&pkg, "").await;
                    });
                } else if let Some(w) = handle.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
        }
    });
}

#[cfg(not(unix))]
fn spawn_single_instance_listener(
    dirs: &Dirs,
    handle: tauri::AppHandle,
    svc: Arc<CoreService>,
) {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    use tokio::net::TcpListener;

    let sock_file = dirs.root.join("anyprofile.ipc");
    tauri::async_runtime::spawn(async move {
        let Ok(ln) = TcpListener::bind(("127.0.0.1", 0)).await else {
            return;
        };
        let Ok(addr) = ln.local_addr() else {
            return;
        };
        let mut rnd = [0u8; 16];
        let _ = getrandom::getrandom(&mut rnd);
        let nonce: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
        let _ = std::fs::write(&sock_file, format!("{}:{nonce}", addr.port()));
        while let Ok((stream, _)) = ln.accept().await {
            let mut br = BufReader::new(stream);
            let mut line = String::new();
            if br.read_line(&mut line).await.is_ok() {
                let Some((got_nonce, cmd)) = line.trim().split_once(' ') else {
                    continue;
                };
                if got_nonce != nonce {
                    continue;
                }
                let _ = br.into_inner().write_all(b"ok\n").await;
                if let Some(pkg) = cmd.strip_prefix("launch-apk:") {
                    let s = Arc::clone(&svc);
                    let pkg = pkg.to_string();
                    tauri::async_runtime::spawn(async move {
                        let _ = s.launch_apk(&pkg, "").await;
                    });
                } else if let Some(w) = handle.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
        }
    });
}

pub fn run() -> i32 {
    process::set_private_umask();
    core_service::updater::clean_stale();
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .try_init();

    let (smoke_mode, smoke_page, smoke_screenshot, launch_apk) = parse_cli_flags();
    let dirs = match Dirs::default_dirs() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("anyprofile dirs: {e}");
            return 1;
        }
    };
    let _ = dirs.ensure();

    // Forward to an already-running instance (e.g. clicking an APK shortcut or dock icon).
    if !smoke_mode && try_forward_to_existing_instance(&dirs, launch_apk.as_deref()) {
        return 0;
    }

    let mut startup_error = String::new();
    let mut db_read_only = false;
    let store = match Store::open(dirs.db(), dirs.backups()) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            db_read_only = true;
            startup_error = format!(
                "Could not open database at {}: {e}. Writes are disabled until resolved.",
                dirs.db().display()
            );
            Arc::new(
                Store::open(":memory:", dirs.backups())
                    .expect("in-memory fallback db must open"),
            )
        }
    };

    let secrets: Arc<dyn SecretStore> = if smoke_mode {
        Arc::new(MemorySecretStore::new())
    } else {
        let vault = Vault::new(dirs.vault(), SystemKeychain);
        if let Err(e) = vault.unlock() {
            if startup_error.is_empty() {
                startup_error = e.to_string();
            }
        } else {
            let _ = vault.move_in();
        }
        Arc::new(vault)
    };

    let app_handle_slot: Arc<Mutex<Option<tauri::AppHandle>>> = Arc::new(Mutex::new(None));
    let emit_handle = Arc::clone(&app_handle_slot);
    let on_change = Arc::new(move |kind: &str| {
        if let Ok(guard) = emit_handle.lock()
            && let Some(h) = guard.as_ref()
        {
            let _ = h.emit("data:changed", kind);
            if kind == "mobile" {
                let _ = h.emit(
                    "mobile:changed",
                    json!({ "deviceId": "", "state": "changed", "phase": "", "error": "" }),
                );
                tray::refresh_tray(h);
            } else if kind == "pro" {
                let _ = h.emit("pro:updated", env!("CARGO_PKG_VERSION"));
            } else if kind == "settings" {
                tray::refresh_tray(h);
            }
        }
    });
    let launch_handle = Arc::clone(&app_handle_slot);
    let on_launch = Arc::new(move |info: browser_engine::launcher::Info| {
        if let Ok(guard) = launch_handle.lock()
            && let Some(h) = guard.as_ref()
        {
            let _ = h.emit("launch:changed", info);
            tray::refresh_tray(h);
        }
    });

    let dirs_for_ipc = dirs.clone();
    let svc = CoreService::new(
        store,
        secrets,
        dirs,
        env!("CARGO_PKG_VERSION"),
        Some(on_change),
        Some(on_launch),
    );
    let state = AppState {
        svc: Arc::clone(&svc),
        api: Mutex::new(None),
        api_error: Mutex::new(String::new()),
        api_reconfig: tokio::sync::Mutex::new(()),
        startup_error,
        db_read_only,
        smoke_mode,
        smoke_page: smoke_page.clone(),
        smoke_screenshot,
        smoke_done: AtomicBool::new(false),
        smoke_passed: AtomicBool::new(false),
        quitting: AtomicBool::new(false),
        recording_video: Mutex::new(HashMap::new()),
        picked_backup: Mutex::new(None),
    };

    let handle_slot_setup = Arc::clone(&app_handle_slot);
    let svc_setup = Arc::clone(&svc);
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![rpc::rpc])
        .on_window_event(move |window, event| {
            // Closing the main window hides to tray instead of terminating active browsers/VMs.
            if !smoke_mode
                && window.label() == "main"
                && let WindowEvent::CloseRequested { api, .. } = event
                && !window.app_handle().state::<AppState>().quitting.load(Ordering::SeqCst)
            {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();
            if let Ok(mut g) = handle_slot_setup.lock() {
                *g = Some(handle.clone());
            }

            // Forward mobile realtime events (agent presence, takeover, ghost cursor, evidence) to webview.
            {
                let h_rt = handle.clone();
                let mut rx = svc_setup.realtime.subscribe();
                tauri::async_runtime::spawn(async move {
                    loop {
                        match rx.recv().await {
                            Ok(ev) => {
                                let _ = h_rt.emit("mobile:realtime", ev);
                            }
                            Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => continue,
                            Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                        }
                    }
                });
            }

            if !smoke_mode {
                let _ = tray::setup_tray(&handle);
                spawn_single_instance_listener(&dirs_for_ipc, handle.clone(), Arc::clone(&svc_setup));

                // Adopt running browser & AVO VM sessions inside Tokio runtime.
                let svc_adopt = Arc::clone(&svc_setup);
                let launch_pkg = launch_apk.clone();
                let h_adopt = handle.clone();
                tauri::async_runtime::spawn(async move {
                    svc_adopt.launcher.adopt_existing();
                    svc_adopt
                        .launcher
                        .spawn_idle_reaper(browser_engine::launcher::AGENT_IDLE_TIMEOUT);
                    if let Ok(devs) = svc_adopt.store.list_mobile_devices(&ProfileFilter::default()) {
                        let mapped: Vec<Device> = devs.iter().map(Device::from).collect();
                        svc_adopt.avo.adopt_running(&mapped).await;
                    }
                    tray::refresh_tray(&h_adopt);
                    if let Some(pkg) = launch_pkg {
                        let _ = svc_adopt.launch_apk(&pkg, "").await;
                    }
                });

                let api_cfg = svc_setup.api_settings();
                if api_cfg.enabled
                    && let Ok(token) = svc_setup.ensure_api_token()
                {
                    let h_handoff = handle.clone();
                    let h_state = handle.clone();
                    let svc_api = Arc::clone(&svc_setup);
                    tauri::async_runtime::spawn(async move {
                        let cb = Arc::new(move || {
                            let _ = h_handoff.emit("data:changed", "handoff");
                        });
                        match ApiServer::start(svc_api, api_cfg.port, &token, Some(cb)).await {
                            Ok(srv) => {
                                if let Ok(mut g) = h_state.state::<AppState>().api.lock() {
                                    *g = Some(srv);
                                }
                                if let Ok(mut e) = h_state.state::<AppState>().api_error.lock() {
                                    e.clear();
                                }
                                tray::refresh_tray(&h_state);
                            }
                            Err(err) => {
                                if let Ok(mut e) = h_state.state::<AppState>().api_error.lock() {
                                    *e = err;
                                }
                            }
                        }
                    });
                }
            } else {
                let h_timeout = handle.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_secs(20));
                    let st = h_timeout.state::<AppState>();
                    if !st.smoke_done.load(Ordering::SeqCst) {
                        eprintln!("[smoke-test] FAIL: timed out waiting for frontend handshake");
                        std::process::exit(1);
                    }
                });
            }
            Ok(())
        })
        .build(tauri::generate_context!());

    let app = match built {
        Ok(a) => a,
        Err(err) => {
            eprintln!("anyprofile tauri: {err}");
            return 1;
        }
    };

    let svc_exit = Arc::clone(&svc);
    let exit_code = Arc::new(AtomicI32::new(0));
    let exit_code_cb = Arc::clone(&exit_code);
    let ipc_sock_exit = svc.dirs.root.join("anyprofile.ipc");

    app.run(move |handle, event| match event {
        #[cfg(target_os = "macos")]
        RunEvent::Reopen { .. } => {
            if let Some(w) = handle.get_webview_window("main") {
                let _ = w.show();
                let _ = w.unminimize();
                let _ = w.set_focus();
            }
        }
        RunEvent::ExitRequested { api, .. } => {
            if !smoke_mode {
                let st = handle.state::<AppState>();
                let active = st.svc.launcher.running_infos().len()
                    + st.svc.avo.running_devices().len();
                if active > 0 && !st.quitting.load(Ordering::SeqCst) {
                    api.prevent_exit();
                    tray::request_quit(handle);
                }
            }
        }
        RunEvent::Exit => {
            if let Ok(mut g) = handle.state::<AppState>().api.lock()
                && let Some(api) = g.take()
            {
                api.close();
            }
            if !smoke_mode {
                let _ = std::fs::remove_file(&ipc_sock_exit);
                // Stop any active screen recordings cleanly.
                let recs: Vec<(Child, String)> = handle
                    .state::<AppState>()
                    .recording_video
                    .lock()
                    .map(|mut g| g.drain().map(|(_, v)| v).collect())
                    .unwrap_or_default();
                for (mut ch, _) in recs {
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                // Shut down all browsers and Android VMs concurrently with a 12s failsafe timeout.
                let s = Arc::clone(&svc_exit);
                tauri::async_runtime::block_on(async move {
                    let _ = tokio::time::timeout(Duration::from_secs(12), async {
                        tokio::join!(s.launcher.stop_all(), s.avo.stop_all());
                    })
                    .await;
                });
            }
            if smoke_mode {
                exit_code_cb.store(
                    handle.state::<AppState>().smoke_exit_code(),
                    Ordering::SeqCst,
                );
            }
        }
        _ => {}
    });

    if smoke_mode {
        exit_code.load(Ordering::SeqCst)
    } else {
        0
    }
}
