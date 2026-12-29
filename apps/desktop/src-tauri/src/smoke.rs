// SPDX-License-Identifier: AGPL-3.0-or-later

//! Zero-permission Retina WKWebView screenshot capture for --smoke-test --screenshot.

use std::time::Duration;

#[cfg(target_os = "macos")]
pub async fn capture_smoke_screenshot(app: &tauri::AppHandle, path: &str) -> Result<(), String> {
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};

    use block2::RcBlock;
    use objc2::MainThreadMarker;
    use objc2::rc::Retained;
    use objc2::runtime::AnyObject;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSData, NSDictionary, NSError, NSString};
    use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};
    use tauri::Manager;

    let out_path = PathBuf::from(path);
    if let Some(parent) = out_path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }

    let window = app
        .get_webview_window("main")
        .ok_or_else(|| "main webview window not found".to_string())?;

    let (tx, rx) = tokio::sync::oneshot::channel::<Result<Vec<u8>, String>>();
    let tx = Arc::new(Mutex::new(Some(tx)));

    window
        .with_webview(move |webview| {
            let tx_cb = Arc::clone(&tx);
            unsafe {
                let mtm = MainThreadMarker::new_unchecked();
                let wk: &WKWebView = &*(webview.inner() as *const WKWebView);
                let cfg = WKSnapshotConfiguration::new(mtm);
                let block = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
                    let res = if !error.is_null() {
                        let err = &*error;
                        Err(err.localizedDescription().to_string())
                    } else if image.is_null() {
                        Err("takeSnapshot returned nil image".to_string())
                    } else {
                        let img = &*image;
                        let Some(tiff) = img.TIFFRepresentation() else {
                            if let Ok(mut guard) = tx_cb.lock()
                                && let Some(sender) = guard.take()
                            {
                                let _ = sender.send(Err("failed to get TIFF representation".into()));
                            }
                            return;
                        };
                        let Some(rep) = NSBitmapImageRep::imageRepWithData(&tiff) else {
                            if let Ok(mut guard) = tx_cb.lock()
                                && let Some(sender) = guard.take()
                            {
                                let _ = sender.send(Err("failed to create bitmap rep".into()));
                            }
                            return;
                        };
                        let empty_props: Retained<NSDictionary<NSString, AnyObject>> =
                            NSDictionary::new();
                        match rep.representationUsingType_properties(
                            NSBitmapImageFileType::PNG,
                            &empty_props,
                        ) {
                            Some(png_data) => {
                                let ns_data: &NSData = &png_data;
                                Ok(ns_data.to_vec())
                            }
                            None => Err("failed to encode PNG".into()),
                        }
                    };
                    if let Ok(mut guard) = tx_cb.lock()
                        && let Some(sender) = guard.take()
                    {
                        let _ = sender.send(res);
                    }
                });
                wk.takeSnapshotWithConfiguration_completionHandler(Some(&cfg), &block);
            }
        })
        .map_err(|e| format!("with_webview failed: {e}"))?;

    let bytes = tokio::time::timeout(Duration::from_secs(10), rx)
        .await
        .map_err(|_| "timed out waiting for WKWebView snapshot".to_string())?
        .map_err(|_| "snapshot channel dropped".to_string())??;

    std::fs::write(&out_path, bytes).map_err(|e| e.to_string())
}

#[cfg(not(target_os = "macos"))]
pub async fn capture_smoke_screenshot(_app: &tauri::AppHandle, _path: &str) -> Result<(), String> {
    let _ = Duration::from_secs(0);
    Ok(())
}
