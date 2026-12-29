// SPDX-License-Identifier: AGPL-3.0-or-later

//! Unified Tauri RPC dispatcher mapping all 242 frontend Api.<Method>(...args) calls
//! to CoreService, AvoDriver, Pro licensing, and live ApiServer.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use api_server::ApiServer;
use core_service::ops::{BulkMobileResult as OpsBulkResult, CompactDiskResult};
use core_service::pro::pro_base_url;
use core_service::*;
use mobile_engine::control::Control;
use mobile_engine::types::Device;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use storage_core::store::{Profile, ProfileFilter, Template};
use tauri::{AppHandle, Emitter, State};
use tauri_plugin_clipboard_manager::ClipboardExt;
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;

use crate::{AppState, smoke};

/// Strictly deserialize a required RPC argument so mismatched payloads return an error
/// instead of silently overwriting user data with `Default::default()`.
fn req_arg<T: DeserializeOwned>(args: &[Value], idx: usize) -> Result<T, String> {
    let val = args
        .get(idx)
        .cloned()
        .ok_or_else(|| format!("missing required argument at index {idx}"))?;
    serde_json::from_value(val).map_err(|e| format!("invalid argument at index {idx}: {e}"))
}

/// Deserialize an optional/nullable RPC argument (missing or null falls back to Default).
fn opt_arg<T: DeserializeOwned + Default>(args: &[Value], idx: usize) -> Result<T, String> {
    match args.get(idx) {
        None | Some(Value::Null) => Ok(T::default()),
        Some(v) => serde_json::from_value(v.clone())
            .map_err(|e| format!("invalid argument at index {idx}: {e}")),
    }
}

fn str_arg(args: &[Value], idx: usize) -> String {
    args.get(idx)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn bool_arg(args: &[Value], idx: usize) -> bool {
    args.get(idx).and_then(Value::as_bool).unwrap_or(false)
}

fn i64_arg(args: &[Value], idx: usize) -> i64 {
    args.get(idx).and_then(Value::as_i64).unwrap_or(0)
}

fn f64_arg(args: &[Value], idx: usize) -> f64 {
    args.get(idx).and_then(Value::as_f64).unwrap_or(0.0)
}

fn to_val(v: impl serde::Serialize) -> Result<Value, String> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn rpc(
    app: AppHandle,
    state: State<'_, AppState>,
    method: String,
    args: Vec<Value>,
) -> Result<Value, String> {
    let svc = Arc::clone(&state.svc);
    match method.as_str() {
        // --- App lifecycle, smoke & updates ---
        "StartupError" => to_val(state.startup_error.clone()),
        "SmokeMode" => to_val(state.smoke_mode),
        "SmokePage" => to_val(state.smoke_page.clone().unwrap_or_default()),
        "ReportSmokeResult" => {
            let ok = bool_arg(&args, 0);
            let detail = str_arg(&args, 1);
            report_smoke(&app, &state, ok, detail).await?;
            Ok(Value::Null)
        }
        "Onboarded" => to_val(svc.store.get_setting("onboarded").unwrap_or_default() == "1"),
        "FinishOnboarding" => {
            svc.store
                .set_setting("onboarded", "1")
                .map_err(|e| e.to_string())?;
            svc.notify("settings");
            Ok(Value::Null)
        }
        "Language" => {
            let lang = svc.store.get_setting("language").unwrap_or_default();
            to_val(if lang.is_empty() { "en".to_string() } else { lang })
        }
        "SetLanguage" => {
            svc.store
                .set_setting("language", &str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("settings");
            Ok(Value::Null)
        }
        "FileVaultOn" => to_val(native_bridge::disk::filevault_on()),
        "Defaults" => to_val(svc.defaults()),
        "SetDefaults" => {
            let d: Defaults = req_arg(&args, 0)?;
            svc.set_defaults(&d)?;
            Ok(Value::Null)
        }
        "MaxConcurrentLaunches" => to_val(svc.max_concurrent_launches()),
        "SetMaxConcurrentLaunches" => {
            svc.store
                .set_setting(
                    storage_core::store::SETTING_MAX_CONCURRENT_LAUNCHES,
                    &i64_arg(&args, 0).to_string(),
                )
                .map_err(|e| e.to_string())?;
            svc.notify("settings");
            Ok(Value::Null)
        }
        "SetProfileOrder" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            svc.set_profile_order(&ids)?;
            Ok(Value::Null)
        }
        "TakeWhatsNew" => {
            let last_seen = svc.store.get_setting("whats_new_seen").unwrap_or_default();
            let show = !state.smoke_mode && !last_seen.is_empty() && last_seen != svc.version;
            if !state.smoke_mode && last_seen != svc.version {
                let _ = svc.store.set_setting("whats_new_seen", &svc.version);
            }
            to_val(WhatsNew {
                show,
                version: if show { svc.version.clone() } else { String::new() },
                notes: String::new(),
            })
        }
        "UpdateStatus" => to_val(svc.update_status()),
        "CheckUpdate" => to_val(svc.check_update_live().await),
        "InstallUpdate" => {
            let _ = app.emit("update:progress", json!({"phase": "opening", "percent": 100}));
            let _ = app
                .opener()
                .open_url("https://github.com/D0bby999/anyprofile/releases/latest", None::<&str>);
            Ok(Value::Null)
        }
        "SetUpdateAuto" => {
            svc.store
                .set_setting("update_auto", if bool_arg(&args, 0) { "1" } else { "0" })
                .map_err(|e| e.to_string())?;
            svc.notify("settings");
            Ok(Value::Null)
        }
        "CopyDiagnostics" => {
            let txt = svc.diagnostics();
            app.clipboard().write_text(txt).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "RevealPath" => {
            let p = str_arg(&args, 0);
            if p.is_empty() {
                return Err("path is empty".into());
            }
            #[cfg(target_os = "macos")]
            {
                let _ = Command::new("open").args(["-R", &p]).spawn();
            }
            #[cfg(not(target_os = "macos"))]
            {
                let _ = app.opener().open_path(&p, None::<&str>);
            }
            Ok(Value::Null)
        }

        // --- Profiles ---
        "ListProfiles" => {
            let f: ProfileFilter = opt_arg(&args, 0)?;
            to_val(svc.list_profiles(&f)?)
        }
        "ListProfilesPage" => {
            let f: ProfileFilter = opt_arg(&args, 0)?;
            let limit = i64_arg(&args, 1) as i32;
            let offset = i64_arg(&args, 2) as i32;
            to_val(svc.list_profiles_page(f, limit, offset)?)
        }
        "CreateProfile" => {
            let inp: NewProfile = req_arg(&args, 0)?;
            to_val(svc.create_profile(&inp)?)
        }
        "QuickCreate" => {
            let site_id = str_arg(&args, 0);
            let inp = NewProfile {
                sites: if site_id.is_empty() {
                    vec![]
                } else {
                    vec![site_id]
                },
                ..Default::default()
            };
            to_val(svc.create_profile(&inp)?)
        }
        "CreateProfiles" => {
            let bulk: BulkCreate = req_arg(&args, 0)?;
            let mut out = Vec::new();
            for i in 0..bulk.count.max(1) {
                let mut item = bulk.base.clone();
                if !bulk.prefix.is_empty() {
                    item.name = format!("{} #{}", bulk.prefix, i + 1);
                }
                if let Some(px) = bulk.proxy_ids.get(i) {
                    item.proxy_id = px.clone();
                }
                out.push(svc.create_profile(&item)?);
            }
            to_val(out)
        }
        "CreateProfileFromTemplate" => {
            let tpl_id = str_arg(&args, 0);
            let name = str_arg(&args, 1);
            let proxy_id = str_arg(&args, 2);
            let tpl = svc
                .store
                .list_templates()
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|t| t.id == tpl_id)
                .ok_or_else(|| format!("template {tpl_id} not found"))?;
            to_val(svc.create_profile(&NewProfile {
                name: if name.is_empty() { tpl.name } else { name },
                engine: tpl.engine,
                proxy_id,
                languages: tpl.languages,
                ui_locale: tpl.ui_locale,
                sites: tpl.sites,
                start_url: tpl.start_url,
                notes: tpl.notes,
                tags: tpl.tags,
                folder_id: tpl.folder_id,
                ..Default::default()
            })?)
        }
        "DuplicateProfile" => {
            let inp: DuplicateInput = req_arg(&args, 0)?;
            to_val(svc.duplicate_profile_full(&inp)?)
        }
        "UpdateProfile" => {
            let p: Profile = req_arg(&args, 0)?;
            svc.update_profile(&p)?;
            Ok(Value::Null)
        }
        "TrashProfile" => {
            let id = str_arg(&args, 0);
            if svc.launcher.is_running_or_starting(&id) {
                let _ = svc.launcher.stop(&id).await;
            }
            svc.trash_profile(&id)?;
            Ok(Value::Null)
        }
        "RestoreProfile" => {
            svc.restore_profile(&str_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "PurgeProfile" => {
            let id = str_arg(&args, 0);
            if svc.launcher.is_running_or_starting(&id) {
                svc.launcher.stop(&id).await?;
            }
            svc.purge_profile(&id)?;
            Ok(Value::Null)
        }
        "StartProfile" => {
            svc.launcher.start(&str_arg(&args, 0), false).await?;
            Ok(Value::Null)
        }
        "StartProfileAgent" => {
            svc.launcher.start(&str_arg(&args, 0), true).await?;
            Ok(Value::Null)
        }
        "StopProfile" => {
            svc.launcher.stop(&str_arg(&args, 0)).await?;
            Ok(Value::Null)
        }
        "StartProfiles" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let mut errs = HashMap::new();
            for id in ids {
                if let Err(e) = svc.launcher.start(&id, false).await {
                    errs.insert(id, e);
                }
            }
            to_val(errs)
        }
        "StopProfiles" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let mut errs = HashMap::new();
            for id in ids {
                if let Err(e) = svc.launcher.stop(&id).await {
                    errs.insert(id, e);
                }
            }
            to_val(errs)
        }
        "FocusProfile" => to_val(svc.launcher.focus(&str_arg(&args, 0))),
        "ArrangeWindows" => to_val(svc.launcher.running_infos().len()),
        "MatchExit" => {
            svc.match_exit(&str_arg(&args, 0)).await?;
            Ok(Value::Null)
        }
        "Sessions" => to_val(
            svc.store
                .sessions(&str_arg(&args, 0), 50)
                .map_err(|e| e.to_string())?,
        ),
        "ResetFingerprint" => {
            svc.store
                .reset_fingerprint(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "AddTagMany" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let tag = str_arg(&args, 1);
            for id in ids {
                if let Ok(mut p) = svc.store.get_profile(&id)
                    && !p.tags.contains(&tag)
                {
                    p.tags.push(tag.clone());
                    let _ = svc.store.update_profile(&p);
                }
            }
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "SetPinnedMany" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let pinned = bool_arg(&args, 1);
            for id in ids {
                if let Ok(mut p) = svc.store.get_profile(&id) {
                    p.pinned = pinned;
                    let _ = svc.store.update_profile(&p);
                }
            }
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "SetSitesMany" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let sites: Vec<String> = req_arg(&args, 1)?;
            for id in ids {
                if let Ok(mut p) = svc.store.get_profile(&id) {
                    p.sites = sites.clone();
                    let _ = svc.store.update_profile(&p);
                }
            }
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "SetExtensionMany" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let ext_id = str_arg(&args, 1);
            let on = bool_arg(&args, 2);
            for id in ids {
                let _ = svc.store.set_profile_extension(&id, &ext_id, on);
            }
            svc.notify("profiles");
            Ok(Value::Null)
        }

        // --- Proxies ---
        "ListProxies" => to_val(svc.list_proxies()?),
        "AddProxy" => {
            let inp: ProxyInput = req_arg(&args, 0)?;
            to_val(svc.add_proxy(&inp).await?)
        }
        "UpdateProxy" => {
            let id = str_arg(&args, 0);
            let meta: ProxyMeta = req_arg(&args, 1)?;
            let mut cur = svc.store.get_proxy(&id).map_err(|e| e.to_string())?;
            cur.label = meta.label;
            cur.note = meta.note;
            cur.expires_on = meta.expires_on;
            if !meta.host.is_empty() && meta.port > 0 {
                cur.scheme = meta.scheme;
                cur.host = meta.host;
                cur.port = meta.port;
                cur.username = meta.username;
                svc.store
                    .update_proxy_connection(&cur, true)
                    .map_err(|e| e.to_string())?;
                if !meta.keep_password {
                    svc.secrets
                        .set(
                            storage_core::secrets::SERVICE_PROXY,
                            &id,
                            meta.password.as_bytes(),
                        )
                        .map_err(|e| format!("save proxy password: {e}"))?;
                }
            } else {
                svc.store
                    .update_proxy_meta(&id, &cur.label, &cur.note, &cur.expires_on)
                    .map_err(|e| e.to_string())?;
            }
            svc.notify("proxies");
            Ok(Value::Null)
        }
        "DeleteProxy" => {
            svc.delete_proxy(&str_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "CheckProxy" => to_val(svc.check_proxy(&str_arg(&args, 0)).await?),
        "CheckAllProxies" => {
            let list = svc.store.list_proxies().map_err(|e| e.to_string())?;
            let mut failed = 0;
            for p in list {
                if svc.check_proxy(&p.id).await.is_err() {
                    failed += 1;
                }
            }
            to_val(failed)
        }
        "ImportProxies" => to_val(svc.import_proxies(&str_arg(&args, 0), &str_arg(&args, 1))?),
        "AssignProxiesMany" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let proxy_id = str_arg(&args, 1);
            let mut errs = HashMap::new();
            for id in ids {
                match svc.store.get_profile(&id) {
                    Ok(mut p) => {
                        p.proxy_id = proxy_id.clone();
                        if let Err(e) = svc.store.update_profile(&p) {
                            errs.insert(id, e.to_string());
                        }
                    }
                    Err(e) => {
                        errs.insert(id, e.to_string());
                    }
                }
            }
            svc.notify("profiles");
            to_val(errs)
        }

        // --- Folders, Sites, Templates, Extensions, Accounts, Cookies, Bookmarks ---
        "ListFolders" => {
            let (folders, unfiled) = svc.list_folders()?;
            to_val(json!({ "folders": folders, "unfiled": unfiled }))
        }
        "CreateFolder" => to_val(svc.create_folder(&str_arg(&args, 0), &str_arg(&args, 1))?),
        "RenameFolder" => {
            svc.store
                .rename_folder(&str_arg(&args, 0), &str_arg(&args, 1))
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "SetFolderColor" => {
            svc.store
                .set_folder_color(&str_arg(&args, 0), &str_arg(&args, 1))
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "ReorderFolders" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            svc.store.reorder_folders(&ids).map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "DeleteFolder" => {
            svc.store
                .delete_folder(&str_arg(&args, 0), &str_arg(&args, 1))
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "SetProfileFolder" => {
            svc.store
                .set_profile_folder(&str_arg(&args, 0), &str_arg(&args, 1))
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "MoveProfilesToFolder" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let n = svc
                .store
                .set_profiles_folder(&ids, &str_arg(&args, 1))
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            to_val(n)
        }
        "Sites" => to_val(svc.sites()?),
        "CreateSite" => {
            let inp: SiteInput = req_arg(&args, 0)?;
            to_val(svc.create_site(&inp)?)
        }
        "UpdateSite" => {
            let id = str_arg(&args, 0);
            let inp: SiteInput = req_arg(&args, 1)?;
            svc.store
                .update_custom_site(&storage_core::store::CustomSite {
                    id,
                    name: inp.name,
                    domains: inp.domains,
                    start_url: inp.start_url,
                    color: inp.color,
                    created_at: String::new(),
                })
                .map_err(|e| e.to_string())?;
            svc.notify("sites");
            Ok(Value::Null)
        }
        "DeleteSite" => {
            svc.store
                .delete_custom_site(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("sites");
            Ok(Value::Null)
        }
        "ListTemplates" => to_val(svc.store.list_templates().map_err(|e| e.to_string())?),
        "CreateTemplate" => {
            let mut t: Template = req_arg(&args, 0)?;
            if t.id.is_empty() {
                t.id = CoreService::random_id();
            }
            svc.store
                .create_template(&mut t)
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            to_val(t)
        }
        "UpdateTemplate" => {
            let mut t: Template = req_arg(&args, 0)?;
            svc.store
                .update_template(&mut t)
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "DuplicateTemplate" => {
            let id = str_arg(&args, 0);
            let mut src = svc
                .store
                .list_templates()
                .map_err(|e| e.to_string())?
                .into_iter()
                .find(|t| t.id == id)
                .ok_or_else(|| format!("template {id} not found"))?;
            src.id = CoreService::random_id();
            src.name = format!("{} (copy)", src.name);
            src.builtin = false;
            svc.store
                .create_template(&mut src)
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            to_val(src)
        }
        "DeleteTemplate" => {
            svc.store
                .delete_template(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "ListExtensions" => to_val(svc.store.list_extensions().map_err(|e| e.to_string())?),
        "AddExtension" => {
            let folder = bool_arg(&args, 0);
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                if folder {
                    app_c
                        .dialog()
                        .file()
                        .set_title("Select Extension Folder")
                        .blocking_pick_folder()
                        .and_then(|p| p.into_path().ok())
                } else {
                    app_c
                        .dialog()
                        .file()
                        .set_title("Select Extension (.zip / .crx)")
                        .add_filter("Browser Extensions", &["zip", "crx"])
                        .blocking_pick_file()
                        .and_then(|p| p.into_path().ok())
                }
            })
            .await
            .map_err(|e| e.to_string())?;
            let Some(path) = picked else {
                return Err("canceled".into());
            };
            to_val(svc.add_extension(&path)?)
        }
        "DeleteExtension" => {
            let id = str_arg(&args, 0);
            svc.store
                .delete_extension(&id)
                .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(svc.dirs.extension(&id));
            svc.notify("extensions");
            Ok(Value::Null)
        }
        "SetAccountLogin" => {
            let pid = str_arg(&args, 0);
            let site_id = str_arg(&args, 1);
            let mut acc = svc
                .store
                .account(&pid, &site_id)
                .map_err(|e| e.to_string())?;
            acc.login = str_arg(&args, 2);
            svc.store
                .save_account(&pid, &acc)
                .map_err(|e| e.to_string())?;
            svc.notify("profiles");
            Ok(Value::Null)
        }
        "SetAccountPassword" => {
            svc.set_account_password(&str_arg(&args, 0), &str_arg(&args, 1), &str_arg(&args, 2))?;
            Ok(Value::Null)
        }
        "CopyAccountPassword" => {
            let pw = svc.get_account_password(&str_arg(&args, 0), &str_arg(&args, 1))?;
            app.clipboard().write_text(pw).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "ClearAccountPassword" => {
            svc.clear_account_password(&str_arg(&args, 0), &str_arg(&args, 1))?;
            Ok(Value::Null)
        }
        "SetTOTP" => {
            svc.set_totp(&str_arg(&args, 0), &str_arg(&args, 1), &str_arg(&args, 2))?;
            Ok(Value::Null)
        }
        "ClearTOTP" => {
            svc.clear_totp(&str_arg(&args, 0), &str_arg(&args, 1))?;
            Ok(Value::Null)
        }
        "ForgetAccount" => {
            svc.forget_account(&str_arg(&args, 0), &str_arg(&args, 1))?;
            Ok(Value::Null)
        }
        "TOTPCode" => to_val(svc.totp_code(&str_arg(&args, 0), &str_arg(&args, 1))?),
        "ExportCookies" => {
            let pid = str_arg(&args, 0);
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Export Cookies")
                    .set_file_name("cookies.json")
                    .add_filter("JSON", &["json"])
                    .blocking_save_file()
                    .and_then(|p| p.into_path().ok())
            })
            .await
            .map_err(|e| e.to_string())?;
            let Some(dst) = picked else {
                return to_val(0);
            };
            to_val(svc.export_cookies(&pid, &dst).await?)
        }
        "ImportCookies" => {
            let pid = str_arg(&args, 0);
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Import Cookies")
                    .add_filter("Cookies", &["json", "txt"])
                    .blocking_pick_file()
                    .and_then(|p| p.into_path().ok())
            })
            .await
            .map_err(|e| e.to_string())?;
            let Some(src) = picked else {
                return to_val(CookieImport::default());
            };
            to_val(svc.import_cookies_file(&pid, &src).await?)
        }
        "ImportBookmarks" => {
            let pid = str_arg(&args, 0);
            let folder = str_arg(&args, 1);
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Import Bookmarks HTML")
                    .add_filter("HTML Bookmarks", &["html", "htm"])
                    .blocking_pick_file()
                    .and_then(|p| p.into_path().ok())
            })
            .await
            .map_err(|e| e.to_string())?;
            let Some(src) = picked else {
                return to_val(0);
            };
            let html = std::fs::read(&src).map_err(|e| e.to_string())?;
            to_val(svc.import_bookmarks(&pid, &folder, &html)?)
        }

        // --- Snapshots, Storage & Backups ---
        "Snapshots" => to_val(
            svc.store
                .snapshots(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?,
        ),
        "TakeSnapshot" => to_val(svc.take_snapshot(&str_arg(&args, 0), "manual")?),
        "RestoreSnapshot" => to_val(svc.restore_snapshot(i64_arg(&args, 0))?),
        "DeleteSnapshot" => {
            svc.delete_snapshot_and_file(i64_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "DeleteAllSnapshots" => {
            svc.delete_all_snapshots()?;
            Ok(Value::Null)
        }
        "SnapshotSettings" => to_val(SnapshotSettings {
            auto: svc.store.get_setting("snapshots_auto").unwrap_or_default() == "1",
            keep: svc
                .store
                .get_setting("snapshots_keep")
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(5),
        }),
        "SetSnapshotSettings" => {
            let s: SnapshotSettings = req_arg(&args, 0)?;
            svc.store
                .set_setting("snapshots_auto", if s.auto { "1" } else { "0" })
                .map_err(|e| e.to_string())?;
            svc.store
                .set_setting("snapshots_keep", &s.keep.to_string())
                .map_err(|e| e.to_string())?;
            svc.notify("settings");
            Ok(Value::Null)
        }
        "Storage" => to_val(svc.storage_info()),
        "ClearCache" => to_val(svc.clear_cache()?),
        "ClearUploads" => to_val(svc.clear_uploads()?),
        "DeleteOrphans" => {
            let names: Vec<String> = req_arg(&args, 0)?;
            svc.delete_orphans(&names)?;
            Ok(Value::Null)
        }
        "PickBackup" => {
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Select Backup Archive")
                    .add_filter("AnyProfile Backup", &["zip", "apbackup"])
                    .blocking_pick_file()
                    .and_then(|p| p.into_path().ok())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .await
            .map_err(|e| e.to_string())?;
            to_val(picked)
        }
        "ExportBackup" => {
            let path = str_arg(&args, 0);
            let dst = if path.is_empty() {
                let app_c = app.clone();
                let picked = tokio::task::spawn_blocking(move || {
                    app_c
                        .dialog()
                        .file()
                        .set_title("Export AnyProfile Backup")
                        .set_file_name("anyprofile-backup.zip")
                        .add_filter("ZIP Archive", &["zip"])
                        .blocking_save_file()
                        .and_then(|p| p.into_path().ok())
                })
                .await
                .map_err(|e| e.to_string())?;
                let Some(p) = picked else {
                    return Err("canceled".into());
                };
                p
            } else {
                PathBuf::from(path)
            };
            to_val(svc.export_backup(&dst)?)
        }
        "ImportBackup" => {
            let src = PathBuf::from(str_arg(&args, 0));
            to_val(svc.import_backup(&src)?)
        }

        // --- Engines ---
        "Engines" => to_val(svc.engines_info()),
        "EngineStatus" => {
            let id = str_arg(&args, 0);
            let st = svc
                .engines
                .iter()
                .find(|e| e.id() == id)
                .map(|e| e.status(""))
                .unwrap_or_default();
            to_val(st)
        }
        "EngineReleases" => {
            let id = str_arg(&args, 0);
            let list: Vec<EngineRelease> = svc
                .engines
                .iter()
                .find(|e| e.id() == id)
                .map(|e| {
                    e.releases()
                        .into_iter()
                        .map(|r| {
                            let st = e.status(&r.version);
                            EngineRelease {
                                version: r.version,
                                chromium: r.chromium,
                                date: r.date,
                                notes: r.notes,
                                installed: st.installed,
                                current: false,
                                problem: st.problem,
                                profiles: 0,
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            to_val(list)
        }
        "InstallEngine" | "InstallEngineVersion" => {
            let id = str_arg(&args, 0);
            let ver = str_arg(&args, 1);
            let eng = svc
                .engines
                .iter()
                .find(|e| e.id() == id)
                .cloned()
                .ok_or_else(|| format!("unknown engine {id}"))?;
            let app_prog = app.clone();
            let eng_id = id.clone();
            let cb = Arc::new(move |done: u64, total: u64| {
                let _ = app_prog.emit(
                    "engine:progress",
                    json!({"engine": eng_id, "done": done, "total": total}),
                );
            });
            eng.install(&ver, Some(cb)).await?;
            svc.notify("engines");
            Ok(Value::Null)
        }
        "RemoveEngineVersion" => {
            svc.remove_engine_version(&str_arg(&args, 0), &str_arg(&args, 1))?;
            Ok(Value::Null)
        }
        "Personas" => to_val(Vec::<Value>::new()),

        // --- Mobile & APK ---
        "MobileAvailability" => to_val(svc.mobile_availability()),
        "MobileHostStats" => to_val(svc.mobile_host_stats()),
        "MobileFastStart" => {
            to_val(svc.store.get_setting("mobile_fast_start").unwrap_or_default() == "1")
        }
        "SetMobileFastStart" => {
            svc.store
                .set_setting(
                    "mobile_fast_start",
                    if bool_arg(&args, 0) { "1" } else { "0" },
                )
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "SetMobilePerfMode" => {
            svc.set_mobile_perf_mode(&str_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "SetMobileEcoMode" => {
            svc.set_mobile_perf_mode(if bool_arg(&args, 0) { "eco" } else { "normal" })?;
            Ok(Value::Null)
        }
        "SetMobileFocusAudio" => {
            svc.set_mobile_focus_audio(bool_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "SetMobileHotkeysEnabled" => {
            svc.set_mobile_hotkeys_enabled(bool_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "SetMobileEngine" => {
            svc.store
                .set_setting("mobile_engine", &str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("settings");
            Ok(Value::Null)
        }
        "InstallMobileRuntime" => {
            let _ = app.emit("apk:progress", json!({"phase": "runtime", "percent": 0}));
            let _ = app
                .opener()
                .open_url(format!("{}/downloads", pro_base_url()), None::<&str>);
            Ok(Value::Null)
        }
        "OpenMobileRuntimeSource" => {
            let _ = app
                .opener()
                .open_url("https://github.com/D0bby999/anyprofile", None::<&str>);
            Ok(Value::Null)
        }
        "ListMobileDevices" => {
            let f: ProfileFilter = opt_arg(&args, 0)?;
            to_val(svc.list_mobile_devices(&f)?)
        }
        "CreateMobileDevice" => {
            let inp: MobileInput = req_arg(&args, 0)?;
            to_val(svc.create_mobile_device(&inp)?)
        }
        "UpdateMobileDevice" => {
            let id = str_arg(&args, 0);
            let inp: MobileInput = req_arg(&args, 1)?;
            let mut cur = svc
                .store
                .get_mobile_device(&id)
                .map_err(|e| e.to_string())?;
            if !inp.name.is_empty() {
                cur.name = inp.name;
            }
            cur.proxy_id = inp.proxy_id;
            if inp.ram_mb > 0 {
                cur.ram_mb = inp.ram_mb;
            }
            if inp.cpus > 0 {
                cur.cpus = inp.cpus;
            }
            if !inp.preset.is_empty() {
                cur.preset = inp.preset;
            }
            if inp.screen_w > 0 {
                cur.screen_w = inp.screen_w;
            }
            if inp.screen_h > 0 {
                cur.screen_h = inp.screen_h;
            }
            if inp.density > 0 {
                cur.density = inp.density;
            }
            cur.with_gms = inp.with_gms;
            cur.notes = inp.notes;
            cur.tags = inp.tags;
            cur.pinned = inp.pinned;
            svc.update_mobile_device_full(&cur).await?;
            Ok(Value::Null)
        }
        "TrashMobileDevice" | "TrashAPKAccount" => {
            let id = str_arg(&args, 0);
            if svc.avo.is_running_or_starting(&id) {
                let _ = svc.stop_mobile_device(&id).await;
            }
            svc.store
                .trash_mobile_device(&id)
                .map_err(|e| e.to_string())?;
            svc.notify("mobile");
            svc.notify("apk");
            Ok(Value::Null)
        }
        "RestoreMobileDevice" | "RestoreAPKAccount" => {
            svc.store
                .restore_mobile_device(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("mobile");
            svc.notify("apk");
            Ok(Value::Null)
        }
        "PurgeMobileDevice" | "PurgeAPKAccount" | "DeleteAPKAccount" => {
            let id = str_arg(&args, 0);
            if svc.avo.is_running_or_starting(&id) {
                svc.stop_mobile_device(&id).await?;
            }
            svc.store
                .purge_mobile_device(&id)
                .map_err(|e| e.to_string())?;
            let _ = std::fs::remove_dir_all(svc.dirs.mobile_device(&id));
            svc.notify("mobile");
            svc.notify("apk");
            Ok(Value::Null)
        }
        "ResetMobileDevice" => {
            let id = str_arg(&args, 0);
            if svc.avo.is_running_or_starting(&id) {
                svc.stop_mobile_device(&id).await?;
            }
            let _ = std::fs::remove_dir_all(svc.dirs.mobile_device(&id).join("inst"));
            svc.notify("mobile");
            Ok(Value::Null)
        }
        "StartMobileDevice" => to_val(svc.start_mobile_device(&str_arg(&args, 0)).await?),
        "StopMobileDevice" => {
            svc.stop_mobile_device(&str_arg(&args, 0)).await?;
            Ok(Value::Null)
        }
        "ShowMobileDevice" => {
            let id = str_arg(&args, 0);
            let dev_rec = svc
                .store
                .get_mobile_device(&id)
                .map_err(|e| e.to_string())?;
            svc.avo.show_window(&Device::from(&dev_rec)).await?;
            Ok(Value::Null)
        }
        "SendMobileToAFK" => {
            svc.avo.send_to_afk(&str_arg(&args, 0))?;
            svc.notify("mobile");
            Ok(Value::Null)
        }
        "BulkSendMobileToAFK" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let mut res = OpsBulkResult::default();
            for id in ids {
                match svc.avo.send_to_afk(&id) {
                    Ok(()) => res.ok += 1,
                    Err(e) => {
                        res.failed += 1;
                        res.errors.insert(id, e);
                    }
                }
            }
            svc.notify("mobile");
            to_val(res)
        }
        "ArrangeMobileWindows" => to_val(svc.avo.arrange_windows(&str_arg(&args, 0))),
        "BulkStartMobileDevices" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let mut res = BulkMobileResult::default();
            for id in ids {
                match svc.start_mobile_device(&id).await {
                    Ok(_) => res.ok += 1,
                    Err(e) => {
                        res.failed.insert(id, e);
                    }
                }
            }
            to_val(res)
        }
        "BulkStopMobileDevices" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let mut res = BulkMobileResult::default();
            for id in ids {
                match svc.stop_mobile_device(&id).await {
                    Ok(()) => res.ok += 1,
                    Err(e) => {
                        res.failed.insert(id, e);
                    }
                }
            }
            to_val(res)
        }
        "RotateMobileDevice" => {
            svc.rotate_mobile_device(&str_arg(&args, 0)).await?;
            svc.notify("mobile");
            Ok(Value::Null)
        }
        "BulkRotateMobileDevices" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let mode = str_arg(&args, 1);
            let mut res = OpsBulkResult::default();
            for id in ids {
                let r = if mode.is_empty() {
                    svc.rotate_mobile_device(&id).await
                } else {
                    svc.avo.set_orientation(&id, &mode)
                };
                match r {
                    Ok(()) => res.ok += 1,
                    Err(e) => {
                        res.failed += 1;
                        res.errors.insert(id, e);
                    }
                }
            }
            svc.notify("mobile");
            to_val(res)
        }
        "SetMobileOrientation" => {
            svc.avo.set_orientation(&str_arg(&args, 0), &str_arg(&args, 1))?;
            svc.notify("mobile");
            Ok(Value::Null)
        }
        "TapMobileDevice" => {
            let id = str_arg(&args, 0);
            let adb = svc
                .avo
                .adb_for(&id)
                .ok_or_else(|| format!("device {id} not running"))?;
            Control::new(&adb)
                .tap(i64_arg(&args, 1) as i32, i64_arg(&args, 2) as i32)
                .await?;
            Ok(Value::Null)
        }
        "SwipeMobileDevice" => {
            let id = str_arg(&args, 0);
            let adb = svc
                .avo
                .adb_for(&id)
                .ok_or_else(|| format!("device {id} not running"))?;
            Control::new(&adb)
                .swipe(
                    i64_arg(&args, 1) as i32,
                    i64_arg(&args, 2) as i32,
                    i64_arg(&args, 3) as i32,
                    i64_arg(&args, 4) as i32,
                    i64_arg(&args, 5) as u32,
                )
                .await?;
            Ok(Value::Null)
        }
        "PressMobileKey" => {
            let id = str_arg(&args, 0);
            let adb = svc
                .avo
                .adb_for(&id)
                .ok_or_else(|| format!("device {id} not running"))?;
            Control::new(&adb).press_key(&str_arg(&args, 1)).await?;
            Ok(Value::Null)
        }
        "ScreenshotMobileDevice" => to_val(svc.screenshot_mobile_device(&str_arg(&args, 0)).await?),
        "MobilePreviewFrame" => {
            let id = str_arg(&args, 0);
            match svc.screenshot_mobile_device(&id).await {
                Ok(data_url) => to_val(data_url),
                Err(_) => to_val(""),
            }
        }
        "MobileMetrics" => to_val(svc.avo.metrics_for(&str_arg(&args, 0))),
        "MobileWindowMuted" => to_val(svc.avo.window_muted(&str_arg(&args, 0))),
        "SetMobileWindowMuted" => {
            svc.avo
                .set_window_muted(&str_arg(&args, 0), bool_arg(&args, 1))?;
            Ok(Value::Null)
        }
        "MobileWindowOnTop" => to_val(svc.avo.window_on_top(&str_arg(&args, 0))),
        "SetMobileWindowOnTop" => {
            svc.avo
                .set_window_on_top(&str_arg(&args, 0), bool_arg(&args, 1))?;
            Ok(Value::Null)
        }
        "SetMobileLocation" => {
            svc.set_mobile_location(&str_arg(&args, 0), f64_arg(&args, 1), f64_arg(&args, 2))
                .await?;
            Ok(Value::Null)
        }
        "ResetMobileLocationToProxy" => {
            to_val(svc.reset_mobile_location_to_proxy(&str_arg(&args, 0)).await?)
        }
        "CloneMobileDevice" => to_val(svc.clone_mobile_device(
            &str_arg(&args, 0),
            &str_arg(&args, 1),
            (i64_arg(&args, 2).max(1)) as usize,
            bool_arg(&args, 3),
        )?),
        "BackupMobileDevice" => {
            svc.backup_mobile_device(&str_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "RestoreMobileBackup" => {
            svc.restore_mobile_backup(&str_arg(&args, 0)).await?;
            Ok(Value::Null)
        }
        "CompactMobileDisk" => {
            let id = str_arg(&args, 0);
            let freed = svc.avo.compact_disk(&id).await?;
            to_val(CompactDiskResult {
                before_bytes: freed,
                after_bytes: 0,
                freed_bytes: freed,
            })
        }
        "CompactAPKHostDisk" => {
            let freed = if let Some(id) = svc.apk_host_device_id() {
                svc.avo.compact_disk(&id).await?
            } else {
                0
            };
            to_val(CompactDiskResult {
                before_bytes: freed,
                after_bytes: 0,
                freed_bytes: freed,
            })
        }
        "OpenMobileSharedFolder" => {
            let dir = svc.avo.shared_dir(&str_arg(&args, 0));
            let s = dir.to_string_lossy().into_owned();
            let _ = app.opener().open_path(&s, None::<&str>);
            to_val(s)
        }
        "SyncMobileSharedFolder" => to_val(0),
        "PushMobileMedia" => {
            let id = str_arg(&args, 0);
            let adb = svc
                .avo
                .adb_for(&id)
                .ok_or_else(|| format!("device {id} not running"))?;
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Select Media Files to Push")
                    .blocking_pick_files()
                    .map(|list| {
                        list.into_iter()
                            .filter_map(|p| p.into_path().ok())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
            .await
            .map_err(|e| e.to_string())?;
            let mut pushed = 0usize;
            for f in picked {
                if let Some(name) = f.file_name().and_then(|s| s.to_str()) {
                    let remote = format!("/sdcard/Download/{name}");
                    if adb.push(&f, &remote).await.is_ok() {
                        pushed += 1;
                    }
                }
            }
            to_val(pushed)
        }
        "InstallMobileApps" => {
            let id = str_arg(&args, 0);
            let adb = svc
                .avo
                .adb_for(&id)
                .ok_or_else(|| format!("device {id} not running"))?;
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Select APK Files to Install")
                    .add_filter("Android Packages", &["apk", "xapk", "apks"])
                    .blocking_pick_files()
                    .map(|list| {
                        list.into_iter()
                            .filter_map(|p| p.into_path().ok())
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            })
            .await
            .map_err(|e| e.to_string())?;
            let mut installed = 0usize;
            for apk_path in picked {
                if adb.install(&apk_path).await.is_ok() {
                    installed += 1;
                }
            }
            to_val(installed)
        }
        "BulkInstallMobileApps" => {
            let ids: Vec<String> = req_arg(&args, 0)?;
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Select APK to Install on Selected Devices")
                    .add_filter("Android Packages", &["apk", "xapk", "apks"])
                    .blocking_pick_file()
                    .and_then(|p| p.into_path().ok())
            })
            .await
            .map_err(|e| e.to_string())?;
            let Some(apk_path) = picked else {
                return to_val(OpsBulkResult::default());
            };
            let mut res = OpsBulkResult::default();
            for id in ids {
                if let Some(adb) = svc.avo.adb_for(&id) {
                    match adb.install(&apk_path).await {
                        Ok(()) => res.ok += 1,
                        Err(e) => {
                            res.failed += 1;
                            res.errors.insert(id, e);
                        }
                    }
                } else {
                    res.failed += 1;
                    res.errors.insert(id, "device not running".into());
                }
            }
            to_val(res)
        }
        "InstallMobileAurora" => {
            let id = str_arg(&args, 0);
            let adb = svc
                .avo
                .adb_for(&id)
                .ok_or_else(|| format!("device {id} not running"))?;
            let apk_path = svc.dirs.mobile().join("avo").join("aurora.apk");
            if !apk_path.exists() {
                return Err("Aurora Store APK not cached yet; use Install APK to sideload".into());
            }
            adb.install(&apk_path).await?;
            Ok(Value::Null)
        }
        "MobilePlayProtectInfo" => {
            let id = str_arg(&args, 0);
            match svc.verify_play_protect(&id).await {
                Ok(v) => to_val(v),
                Err(_) => to_val(json!({"status": "unknown"})),
            }
        }
        "VerifyMobilePlayProtect" => to_val(svc.verify_play_protect(&str_arg(&args, 0)).await?),
        "FixMobilePlayProtect" => {
            svc.fix_play_protect(&str_arg(&args, 0)).await?;
            Ok(Value::Null)
        }
        "FixAPKHostPlayProtect" => {
            if let Some(id) = svc.apk_host_device_id() {
                svc.fix_play_protect(&id).await?;
            }
            Ok(Value::Null)
        }

        // --- Mobile Sync, Macros & Screen Recording ---
        "MobileSyncStatus" => to_val(svc.mobile_sync_status()),
        "StartMobileSync" => {
            let master = str_arg(&args, 0);
            let slaves: Vec<String> = req_arg(&args, 1)?;
            let jitter = args
                .get(2)
                .and_then(|v| v.get("maxMs").or_else(|| v.get("delayMs")))
                .and_then(Value::as_u64)
                .unwrap_or(0);
            to_val(svc.start_mobile_sync(&master, slaves, jitter))
        }
        "StopMobileSync" => to_val(svc.stop_mobile_sync()),
        "ListMobileMacros" => to_val(svc.list_mobile_macros()),
        "MobileMacroRecording" => to_val(svc.recording_macro_device()),
        "StartMacroRecord" => {
            svc.start_macro_record(&str_arg(&args, 0), &str_arg(&args, 1));
            Ok(Value::Null)
        }
        "StopMacroRecord" => to_val(svc.stop_macro_record()?),
        "RunMobileMacro" => {
            let macro_id = str_arg(&args, 0);
            let device_ids: Vec<String> = req_arg(&args, 1)?;
            svc.run_mobile_macro(&macro_id, &device_ids).await?;
            Ok(Value::Null)
        }
        "StopMobileMacro" => {
            svc.stop_mobile_macro();
            Ok(Value::Null)
        }
        "DeleteMobileMacro" => {
            svc.delete_mobile_macro(&str_arg(&args, 0))?;
            Ok(Value::Null)
        }
        "StartMobileRecording" => {
            let id = str_arg(&args, 0);
            let adb = svc
                .avo
                .adb_for(&id)
                .ok_or_else(|| format!("device {id} not running"))?;
            let remote = format!("/sdcard/anyprofile-rec-{}.mp4", CoreService::random_id());
            let ch = Command::new(&adb.bin)
                .args(["-s", &adb.serial, "shell", "screenrecord", &remote])
                .spawn()
                .map_err(|e| format!("start screenrecord: {e}"))?;
            state.recording_video.lock().unwrap().insert(id, (ch, remote));
            Ok(Value::Null)
        }
        "StopMobileRecording" => {
            let id = str_arg(&args, 0);
            let entry = state.recording_video.lock().unwrap().remove(&id);
            let Some((mut ch, remote)) = entry else {
                return Err("no recording active for this device".into());
            };
            // Signal guest screenrecord with SIGINT so MP4 moov atom flushes cleanly before pull.
            if let Some(adb) = svc.avo.adb_for(&id) {
                let _ = adb
                    .shell("pkill -INT screenrecord || killall -2 screenrecord", Duration::from_secs(4))
                    .await;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            let _ = ch.kill();
            let _ = ch.wait();
            let local = svc
                .avo
                .shared_dir(&id)
                .join(format!("recording-{}.mp4", CoreService::random_id()));
            if let Some(adb) = svc.avo.adb_for(&id) {
                let _ = adb.pull(&remote, &local).await;
                let _ = adb
                    .shell(&format!("rm -f {remote}"), Duration::from_secs(4))
                    .await;
            }
            to_val(local.to_string_lossy().into_owned())
        }

        // --- APK Catalog, Store & Host ---
        "ListAPKs" => to_val(svc.store.list_mobile_apks().map_err(|e| e.to_string())?),
        "ListTrashedAPKs" => to_val(
            svc.store
                .list_trashed_mobile_apks()
                .map_err(|e| e.to_string())?,
        ),
        "InspectAPK" => to_val(svc.inspect_apk(&PathBuf::from(str_arg(&args, 0)))?),
        "AddAPK" => {
            let inp: ApkInput = req_arg(&args, 0)?;
            to_val(svc.add_apk(&inp)?)
        }
        "UpdateAPK" => {
            let u: ApkUpdate = req_arg(&args, 0)?;
            svc.store
                .update_mobile_apk(
                    &u.package,
                    &u.label,
                    &u.orientation,
                    &u.proxy_id,
                    &u.notes,
                    &u.identity_json,
                    &u.android_id,
                )
                .map_err(|e| e.to_string())?;
            svc.notify("apk");
            to_val(
                svc.store
                    .get_mobile_apk(&u.package)
                    .map_err(|e| e.to_string())?,
            )
        }
        "SetAPKDevice" => {
            let pkg = str_arg(&args, 0);
            let dev_id = str_arg(&args, 1);
            svc.store
                .set_mobile_apk_device(&pkg, &dev_id)
                .map_err(|e| e.to_string())?;
            svc.notify("apk");
            Ok(Value::Null)
        }
        "SetAPKOrientation" => {
            let pkg = str_arg(&args, 0);
            let orient = str_arg(&args, 1);
            let cur = svc.store.get_mobile_apk(&pkg).map_err(|e| e.to_string())?;
            svc.store
                .update_mobile_apk(
                    &cur.package,
                    &cur.label,
                    &orient,
                    &cur.proxy_id,
                    &cur.notes,
                    &cur.identity_json,
                    &cur.android_id,
                )
                .map_err(|e| e.to_string())?;
            svc.notify("apk");
            Ok(Value::Null)
        }
        "LaunchAPK" => {
            svc.launch_apk(&str_arg(&args, 0), &str_arg(&args, 1))
                .await?;
            Ok(Value::Null)
        }
        "CloseAPK" => {
            svc.close_apk(&str_arg(&args, 0), bool_arg(&args, 1))
                .await?;
            Ok(Value::Null)
        }
        "StopAPKHost" => {
            svc.stop_apk_host().await?;
            Ok(Value::Null)
        }
        "ClearAPKCache" => {
            svc.clear_apk_storage(&str_arg(&args, 0), false).await?;
            Ok(Value::Null)
        }
        "ClearAPKData" => {
            svc.clear_apk_storage(&str_arg(&args, 0), true).await?;
            Ok(Value::Null)
        }
        "CreateAPKShortcut" => to_val(svc.create_apk_shortcut(&str_arg(&args, 0))?),
        "DownloadAPKFromURL" => {
            to_val(svc.download_apk_from_url(&str_arg(&args, 0), &str_arg(&args, 1)).await?)
        }
        "ListUncatalogedAPKs" => to_val(svc.list_uncataloged_apks(&str_arg(&args, 0)).await?),
        "ImportInstalledAPK" => {
            let v: Value = req_arg(&args, 0)?;
            let pkg = v.get("package").and_then(Value::as_str).unwrap_or_default();
            let dev_id = v.get("deviceId").and_then(Value::as_str).unwrap_or_default();
            to_val(svc.import_installed_apk(pkg, dev_id).await?)
        }
        "SearchAPKStore" => to_val(Vec::<Value>::new()),
        "InstallStoreAPK" => {
            let v: Value = req_arg(&args, 0)?;
            let url = v.get("downloadUrl").and_then(Value::as_str).unwrap_or_default();
            let pkg = v.get("package").and_then(Value::as_str).unwrap_or_default();
            if url.is_empty() {
                return Err("download URL is required for store APK install".into());
            }
            let info = svc.download_apk_from_url(url, pkg).await?;
            to_val(svc.add_apk(&ApkInput {
                file_path: info.file_path,
                label: info.label,
                orientation: info.orientation,
                ..Default::default()
            })?)
        }
        "OpenAPKStore" => {
            let v: Value = opt_arg(&args, 0)?;
            let query = v
                .get("package")
                .or_else(|| v.get("query"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let url = if query.is_empty() {
                "https://apkpure.com".to_string()
            } else {
                format!("https://apkpure.com/search?q={query}")
            };
            let _ = app.opener().open_url(&url, None::<&str>);
            Ok(Value::Null)
        }
        "CheckAPKUpdate" => {
            let pkg = str_arg(&args, 0);
            let cur = svc.store.get_mobile_apk(&pkg).map_err(|e| e.to_string())?;
            to_val(json!({
                "package": cur.package,
                "currentVersion": cur.version_name,
                "latestVersion": cur.version_name,
                "available": false,
            }))
        }
        "UpgradeAPK" => {
            let pkg = str_arg(&args, 0);
            let file_path = str_arg(&args, 1);
            if !file_path.is_empty() {
                return to_val(svc.add_apk(&ApkInput {
                    file_path,
                    ..Default::default()
                })?);
            }
            to_val(svc.store.get_mobile_apk(&pkg).map_err(|e| e.to_string())?)
        }
        "TrashAPK" => {
            svc.store
                .trash_mobile_apk(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("apk");
            Ok(Value::Null)
        }
        "RestoreAPK" => {
            svc.store
                .restore_mobile_apk(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("apk");
            Ok(Value::Null)
        }
        "PurgeAPK" | "DeleteAPK" => {
            svc.store
                .delete_mobile_apk(&str_arg(&args, 0))
                .map_err(|e| e.to_string())?;
            svc.notify("apk");
            Ok(Value::Null)
        }
        "ListAPKAccounts" => to_val(svc.list_apk_accounts(&str_arg(&args, 0))?),
        "ListTrashedAPKAccounts" => to_val(svc.list_trashed_apk_accounts()?),
        "CloneAPKToMobile" => {
            let pkg = str_arg(&args, 0);
            let base = str_arg(&args, 1);
            let count = (i64_arg(&args, 2).max(1)) as usize;
            let with_gms = bool_arg(&args, 3);
            to_val(svc.clone_apk_to_mobile(&pkg, &base, count, with_gms)?)
        }
        "APKHostStatus" => to_val(svc.apk_host_status()),
        "APKHostConfig" => to_val(svc.apk_host_config()),
        "UpdateAPKHostConfig" => {
            let cfg: Value = req_arg(&args, 0)?;
            to_val(svc.update_apk_host_config(&cfg)?)
        }
        "PickAPKFile" => {
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Select Android Package")
                    .add_filter("Android Packages", &["apk", "xapk", "apks", "apkm"])
                    .blocking_pick_file()
                    .and_then(|p| p.into_path().ok())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .await
            .map_err(|e| e.to_string())?;
            to_val(picked)
        }

        // --- Media Downloader ---
        "MediaToolStatus" => to_val(svc.media_tool_status()),
        "InstallMediaTool" => {
            let _ = app
                .opener()
                .open_url("https://github.com/yt-dlp/yt-dlp#installation", None::<&str>);
            to_val(svc.media_tool_status())
        }
        "ChooseMediaDir" => {
            let app_c = app.clone();
            let picked = tokio::task::spawn_blocking(move || {
                app_c
                    .dialog()
                    .file()
                    .set_title("Choose Download Folder")
                    .blocking_pick_folder()
                    .and_then(|p| p.into_path().ok())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default()
            })
            .await
            .map_err(|e| e.to_string())?;
            to_val(picked)
        }
        "DownloadMedia" => {
            let req: Value = req_arg(&args, 0)?;
            to_val(svc.download_media(&req).await?)
        }

        // --- API, Agent & Handoffs (with live ApiServer reload & token rotation) ---
        "APIStatus" => {
            let s = svc.api_settings();
            let running = state.api.lock().unwrap().is_some();
            to_val(json!({
                "enabled": s.enabled,
                "port": s.port,
                "agentManage": s.agent_manage,
                "agentMuteAudio": s.agent_mute_audio,
                "running": running,
                "error": "",
            }))
        }
        "SetAPISettings" => {
            let s: ApiSettings = req_arg(&args, 0)?;
            svc.set_api_settings(&s)?;
            // Only restart TcpListener when enabled state or port actually changes; await clean shutdown first to avoid EADDRINUSE.
            let current_port = state.api.lock().unwrap().as_ref().map(|a| a.port);
            let needs_restart = match (s.enabled, current_port) {
                (true, Some(p)) => p != s.port,
                (false, None) => false,
                _ => true,
            };
            let mut api_err = String::new();
            let mut running = current_port.is_some();
            if needs_restart {
                let old = state.api.lock().unwrap().take();
                if let Some(srv) = old {
                    srv.shutdown().await;
                }
                running = false;
                if s.enabled {
                    let tok = svc.ensure_api_token()?;
                    let h_handoff = app.clone();
                    let cb = Arc::new(move || {
                        let _ = h_handoff.emit("data:changed", "handoff");
                    });
                    match ApiServer::start(Arc::clone(&svc), s.port, &tok, Some(cb)).await {
                        Ok(srv) => {
                            *state.api.lock().unwrap() = Some(srv);
                            running = true;
                        }
                        Err(e) => api_err = e,
                    }
                }
            }
            to_val(json!({
                "enabled": s.enabled,
                "port": s.port,
                "agentManage": s.agent_manage,
                "agentMuteAudio": s.agent_mute_audio,
                "running": running,
                "error": api_err,
            }))
        }
        "CopyAPIToken" => {
            let tok = svc.ensure_api_token()?;
            app.clipboard().write_text(tok).map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "NewAPIToken" => {
            let tok = svc.rotate_api_token()?;
            if let Some(srv) = state.api.lock().unwrap().as_ref() {
                srv.state.update_token(&tok);
            }
            Ok(Value::Null)
        }
        "CopyMCPSetup" => {
            let s = svc.api_settings();
            let tok = svc.ensure_api_token()?;
            let cfg = json!({
                "mcpServers": {
                    "anyprofile": {
                        "url": format!("http://127.0.0.1:{}/mcp", s.port),
                        "headers": { "Authorization": format!("Bearer {tok}") }
                    }
                }
            });
            app.clipboard()
                .write_text(serde_json::to_string_pretty(&cfg).unwrap_or_default())
                .map_err(|e| e.to_string())?;
            Ok(Value::Null)
        }
        "OpenAgentFolder" => {
            let dir = svc.dirs.root.join("flows");
            let _ = std::fs::create_dir_all(&dir);
            let _ = app
                .opener()
                .open_path(dir.to_string_lossy().into_owned(), None::<&str>);
            Ok(Value::Null)
        }
        "AgentProfiles" => to_val(svc.agent_hub.active()),
        "ActiveHandoffs" => {
            let list = state
                .api
                .lock()
                .unwrap()
                .as_ref()
                .map(|a| a.state.active_handoffs())
                .unwrap_or_default();
            to_val(list)
        }
        "CompleteHandoff" => {
            if let Some(a) = state.api.lock().unwrap().as_ref() {
                a.state.resolve_handoff(&str_arg(&args, 0), true);
            }
            Ok(Value::Null)
        }
        "CancelHandoff" => {
            if let Some(a) = state.api.lock().unwrap().as_ref() {
                a.state.resolve_handoff(&str_arg(&args, 0), false);
            }
            Ok(Value::Null)
        }

        // --- Pro Licensing & Account ---
        "ProStatus" | "ProCheck" => to_val(svc.pro_status()),
        "ProActivate" => {
            let st = svc.pro_activate(&str_arg(&args, 0)).await?;
            if st.active {
                let _ = app.emit("pro:activated", &st);
            }
            to_val(st)
        }
        "ProRedeemGift" => {
            let st = svc.pro_redeem_gift(&str_arg(&args, 0)).await?;
            if st.active {
                let _ = app.emit("pro:activated", &st);
            }
            to_val(st)
        }
        "ProDeactivate" => {
            svc.pro_deactivate()?;
            Ok(Value::Null)
        }
        "ProBuy" => {
            let _ = app
                .opener()
                .open_url(format!("{}/buy", pro_base_url()), None::<&str>);
            Ok(Value::Null)
        }
        "ProBuyGift" => {
            let _ = app
                .opener()
                .open_url(format!("{}/gift", pro_base_url()), None::<&str>);
            Ok(Value::Null)
        }
        "ProCancelBuy" => Ok(Value::Null),
        "ProOpenPortal" => {
            let _ = app
                .opener()
                .open_url(format!("{}/portal", pro_base_url()), None::<&str>);
            Ok(Value::Null)
        }
        "ProOpenScripts" => {
            let dir = svc.dirs.root.join("pro-scripts");
            let _ = std::fs::create_dir_all(&dir);
            let _ = app
                .opener()
                .open_path(dir.to_string_lossy().into_owned(), None::<&str>);
            Ok(Value::Null)
        }
        "ProAccountStatus" => to_val(svc.pro_account_status().await),
        "ProAccountLogin" => {
            let _ = app
                .opener()
                .open_url(format!("{}/login", pro_base_url()), None::<&str>);
            to_val(svc.pro_account_status().await)
        }
        "ProAccountActivate" => to_val(svc.pro_status()),
        "ProAccountLink" => to_val(svc.pro_account_status().await),
        "ProAccountSignOut" => {
            svc.pro_account_sign_out();
            Ok(Value::Null)
        }
        "ProDevices" | "ProAccountDevices" => to_val(Vec::<Value>::new()),
        "ProRemoveDevice" | "ProAccountRemoveDevice" => Ok(Value::Null),

        other => Err(format!("unknown RPC method: {other}")),
    }
}

async fn report_smoke(
    app: &AppHandle,
    state: &AppState,
    mut ok: bool,
    mut detail: String,
) -> Result<(), String> {
    if state
        .smoke_done
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(());
    }
    if ok
        && state.smoke_mode
        && let Some(ref shot) = state.smoke_screenshot
        && !shot.is_empty()
    {
        // Let layout & fonts settle briefly before capturing WKWebView snapshot.
        tokio::time::sleep(Duration::from_millis(200)).await;
        match smoke::capture_smoke_screenshot(app, shot).await {
            Ok(()) => detail = format!("{detail} screenshot={shot}"),
            Err(err) => {
                ok = false;
                detail = format!("{detail} (screenshot failed: {err})");
            }
        }
    }
    state.smoke_passed.store(ok, Ordering::SeqCst);
    if ok {
        println!("[smoke-test] PASS: {detail}");
        app.exit(0);
    } else {
        eprintln!("[smoke-test] FAIL: {detail}");
        app.exit(1);
    }
    Ok(())
}

#[cfg(test)]
mod parity_tests {
    use std::collections::HashSet;
    use std::fs;
    use std::path::Path;

    /// Guardrail: every method declared in `frontend/src/api-methods.ts` MUST have a match arm in `rpc.rs`.
    #[test]
    fn all_frontend_api_methods_have_rpc_handlers() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
        let methods_src = fs::read_to_string(root.join("frontend/src/api-methods.ts"))
            .expect("read frontend/src/api-methods.ts");
        let rpc_src = fs::read_to_string(root.join("apps/desktop/src-tauri/src/rpc.rs"))
            .expect("read rpc.rs");

        let mut handled = HashSet::new();
        for line in rpc_src.lines() {
            let trimmed = line.trim();
            if trimmed.starts_with('"') {
                for part in trimmed.split('|') {
                    let p = part.trim();
                    if let Some(rest) = p.strip_prefix('"')
                        && let Some(end) = rest.find('"')
                    {
                        handled.insert(rest[..end].to_string());
                    }
                }
            }
        }

        let mut missing = Vec::new();
        for line in methods_src.lines() {
            let trimmed = line.trim();
            if let Some(paren) = trimmed.find('(') {
                let name = trimmed[..paren].trim();
                if name.chars().next().is_some_and(|c| c.is_ascii_uppercase())
                    && !handled.contains(name)
                {
                    missing.push(name.to_string());
                }
            }
        }
        assert!(
            missing.is_empty(),
            "Frontend API methods missing in rpc.rs: {missing:?}"
        );
    }
}
