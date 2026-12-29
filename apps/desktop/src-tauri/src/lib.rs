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
use native_bridge::{SystemKeychain, process};
use storage_core::secrets::{MemorySecretStore, SecretStore};
use storage_core::{Dirs, Store, Vault};
use tauri::{Emitter, Manager, RunEvent};

pub struct AppState {
    pub svc: Arc<CoreService>,
    pub api: Mutex<Option<ApiServer>>,
    pub startup_error: String,
    pub smoke_mode: bool,
    pub smoke_page: Option<String>,
    pub smoke_screenshot: Option<String>,
    pub smoke_done: AtomicBool,
    pub smoke_passed: AtomicBool,
    pub recording_video: Mutex<HashMap<String, (Child, String)>>,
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

pub fn run() -> i32 {
    process::set_private_umask();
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

    let mut startup_error = String::new();
    let store = match Store::open(dirs.db(), dirs.backups()) {
        Ok(s) => Arc::new(s),
        Err(e) => {
            startup_error = format!(
                "Could not open database at {}: {e}. Writes are disabled until resolved.",
                dirs.db().display()
            );
            // In-memory store avoids touching /tmp while letting the UI display StartupError cleanly.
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
            // Migrate any legacy per-service OS keychain secrets into secrets.vault on startup.
            let _ = vault.move_in();
        }
        Arc::new(vault)
    };

    let app_handle_slot: Arc<Mutex<Option<tauri::AppHandle>>> = Arc::new(Mutex::new(None));
    let emit_handle = Arc::clone(&app_handle_slot);
    let on_change = Arc::new(move |kind: &str| {
        if let Some(h) = emit_handle.lock().unwrap().as_ref() {
            let _ = h.emit("data:changed", kind);
            if kind == "mobile" {
                let _ = h.emit("mobile:changed", kind);
            } else if kind == "pro" {
                let _ = h.emit("pro:updated", kind);
            }
        }
    });
    let launch_handle = Arc::clone(&app_handle_slot);
    let on_launch = Arc::new(move |info: browser_engine::launcher::Info| {
        if let Some(h) = launch_handle.lock().unwrap().as_ref() {
            let _ = h.emit("launch:changed", info);
        }
    });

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
        startup_error,
        smoke_mode,
        smoke_page: smoke_page.clone(),
        smoke_screenshot,
        smoke_done: AtomicBool::new(false),
        smoke_passed: AtomicBool::new(false),
        recording_video: Mutex::new(HashMap::new()),
    };

    let handle_slot_setup = Arc::clone(&app_handle_slot);
    let svc_setup = Arc::clone(&svc);
    let built = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_opener::init())
        .manage(state)
        .invoke_handler(tauri::generate_handler![rpc::rpc])
        .setup(move |app| {
            let handle = app.handle().clone();
            *handle_slot_setup.lock().unwrap() = Some(handle.clone());

            if !smoke_mode {
                let _ = tray::setup_tray(&handle);
                // Adopt existing browser sessions inside Tokio runtime so exit watchers spawn properly.
                let svc_adopt = Arc::clone(&svc_setup);
                let launch_pkg = launch_apk.clone();
                tauri::async_runtime::spawn(async move {
                    svc_adopt.launcher.adopt_existing();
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
                        if let Ok(srv) =
                            ApiServer::start(svc_api, api_cfg.port, &token, Some(cb)).await
                        {
                            *h_state.state::<AppState>().api.lock().unwrap() = Some(srv);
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

    app.run(move |handle, event| {
        if let RunEvent::Exit = event {
            if let Some(api) = handle.state::<AppState>().api.lock().unwrap().take() {
                api.close();
            }
            if !smoke_mode {
                // Stop any active screen recordings cleanly.
                let recs: Vec<(Child, String)> = handle
                    .state::<AppState>()
                    .recording_video
                    .lock()
                    .unwrap()
                    .drain()
                    .map(|(_, v)| v)
                    .collect();
                for (mut ch, _) in recs {
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                // Shut down all browsers and Android VMs concurrently so Quit never blocks serially.
                let s = Arc::clone(&svc_exit);
                tauri::async_runtime::block_on(async move {
                    tokio::join!(s.launcher.stop_all(), s.avo.stop_all());
                });
            }
            if smoke_mode {
                exit_code_cb.store(
                    handle.state::<AppState>().smoke_exit_code(),
                    Ordering::SeqCst,
                );
            }
        }
    });

    if smoke_mode {
        exit_code.load(Ordering::SeqCst)
    } else {
        0
    }
}
