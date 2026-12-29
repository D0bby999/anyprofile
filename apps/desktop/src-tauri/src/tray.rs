// SPDX-License-Identifier: AGPL-3.0-or-later

//! Cross-platform native system tray with live session counters, Stop All, i18n, and quit guard.

use std::sync::atomic::Ordering;

use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

use crate::AppState;

const TRAY_ID: &str = "anyprofile-tray";

fn build_menu(app: &AppHandle) -> tauri::Result<Menu<tauri::Wry>> {
    let state = app.state::<AppState>();
    let vi = state
        .svc
        .store
        .get_setting("language")
        .unwrap_or_default()
        == "vi";
    let browsers = state.svc.launcher.running_infos().len();
    let mobiles = state.svc.avo.running_devices().len();
    let api_on = state
        .api
        .lock()
        .map(|g| g.is_some())
        .unwrap_or(false);

    let status_text = if vi {
        format!(
            "Trình duyệt: {browsers} · Mobile: {mobiles} · API: {}",
            if api_on { "Bật" } else { "Tắt" }
        )
    } else {
        format!(
            "Browsers: {browsers} · Mobile: {mobiles} · API: {}",
            if api_on { "On" } else { "Off" }
        )
    };
    let status = MenuItem::with_id(app, "status", status_text, false, None::<&str>)?;
    let open = MenuItem::with_id(
        app,
        "open",
        if vi { "Mở AnyProfile" } else { "Open AnyProfile" },
        true,
        None::<&str>,
    )?;
    let stop_all = MenuItem::with_id(
        app,
        "stop-all",
        if vi {
            "Dừng tất cả phiên đang chạy"
        } else {
            "Stop All Running Sessions"
        },
        browsers + mobiles > 0,
        None::<&str>,
    )?;
    let settings = MenuItem::with_id(
        app,
        "settings",
        if vi { "Cài đặt..." } else { "Settings..." },
        true,
        None::<&str>,
    )?;
    let updates = MenuItem::with_id(
        app,
        "updates",
        if vi {
            "Kiểm tra cập nhật..."
        } else {
            "Check for Updates..."
        },
        true,
        None::<&str>,
    )?;
    let sep1 = PredefinedMenuItem::separator(app)?;
    let sep2 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(
        app,
        "quit",
        if vi { "Thoát AnyProfile" } else { "Quit AnyProfile" },
        true,
        None::<&str>,
    )?;

    Menu::with_items(
        app,
        &[&status, &sep1, &open, &stop_all, &settings, &updates, &sep2, &quit],
    )
}

pub fn refresh_tray(app: &AppHandle) {
    if let Some(tray) = app.tray_by_id(TRAY_ID)
        && let Ok(menu) = build_menu(app)
    {
        let _ = tray.set_menu(Some(menu));
    }
}

pub fn request_quit(app: &AppHandle) {
    let state = app.state::<AppState>();
    let browsers = state.svc.launcher.running_infos().len();
    let mobiles = state.svc.avo.running_devices().len();
    if browsers + mobiles == 0 {
        state.quitting.store(true, Ordering::SeqCst);
        app.exit(0);
        return;
    }
    let vi = state
        .svc
        .store
        .get_setting("language")
        .unwrap_or_default()
        == "vi";
    let msg = if vi {
        format!(
            "Đang có {browsers} trình duyệt và {mobiles} máy ảo Android đang chạy. Đóng tất cả và thoát?"
        )
    } else {
        format!(
            "{browsers} browser(s) and {mobiles} Android device(s) are still running. Close all and quit?"
        )
    };
    let h = app.clone();
    app.dialog()
        .message(msg)
        .title("AnyProfile")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancelCustom(
            if vi {
                "Đóng tất cả và thoát".into()
            } else {
                "Close all and quit".into()
            },
            if vi { "Hủy".into() } else { "Cancel".into() },
        ))
        .show(move |confirmed| {
            if confirmed {
                h.state::<AppState>().quitting.store(true, Ordering::SeqCst);
                h.exit(0);
            }
        });
}

pub fn setup_tray(app: &AppHandle) -> tauri::Result<()> {
    let menu = build_menu(app)?;
    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip("AnyProfile")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "open" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            "stop-all" => {
                let svc = app.state::<AppState>().svc.clone();
                let h = app.clone();
                tauri::async_runtime::spawn(async move {
                    tokio::join!(svc.launcher.stop_all(), svc.avo.stop_all());
                    refresh_tray(&h);
                });
            }
            "settings" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
                let _ = app.emit("menu", "settings");
            }
            "updates" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
                let _ = app.emit("menu", "check-update");
            }
            "quit" => {
                request_quit(app);
            }
            _ => {}
        });

    #[cfg(target_os = "macos")]
    {
        if let Ok(icon) =
            tauri::image::Image::from_bytes(include_bytes!("../icons/tray-template.png"))
        {
            builder = builder.icon_templated(icon);
        } else if let Some(icon) = app.default_window_icon().cloned() {
            builder = builder.icon(icon);
        }
    }
    #[cfg(not(target_os = "macos"))]
    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}
