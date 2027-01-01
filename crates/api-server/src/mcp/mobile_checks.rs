// SPDX-License-Identifier: AGPL-3.0-or-later
use super::{ServerState, dispatch_tool};
use core_service::CoreService;
use futures_util::future::join_all;
use mobile_engine::{avo::StartOptions, types::Device};
use serde_json::{Value, json};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use storage_core::{Dirs, MemorySecretStore, Store, store::MobileDevice};

fn sandbox(root: &std::path::Path) -> Arc<ServerState> {
    let dirs = Dirs::new(root);
    dirs.ensure().unwrap();
    let store = Arc::new(Store::open(dirs.db(), dirs.backups()).unwrap());
    let svc = CoreService::new(
        store,
        Arc::new(MemorySecretStore::new()),
        dirs,
        env!("CARGO_PKG_VERSION"),
        None,
        None,
    );
    Arc::new(ServerState {
        svc,
        token_hash: Default::default(),
        next_handoff_token: Default::default(),
        handoffs: Default::default(),
        pending_return_to_agent: Default::default(),
        sessions: Default::default(),
        traces: Default::default(),
        on_handoff: Arc::new(|| {}),
        mobile_scheduler: Default::default(),
    })
}

async fn check_matrix(st: &Arc<ServerState>, ids: &[String]) -> Result<(), String> {
    let mut targets = vec!["offline-control".to_string()];
    targets.extend_from_slice(ids);
    dispatch_tool(st, "hivemind_compile_skill", &json!({"name":"qa", "steps":[
        {"op":"device_current_app", "params":{"device":"offline-control"}},
        {"op":"vm_execute_chunk", "params":{"device":"offline-control","steps":[{"op":"wait", "ms":10}]}}
    ]})).await?;
    let start = Instant::now();
    let answer = dispatch_tool(
        st,
        "hivemind_run_skill",
        &json!({"name":"qa", "devices":targets}),
    )
    .await?;
    let parsed: Value = serde_json::from_str(answer[0]["text"].as_str().unwrap_or(""))
        .map_err(|e| e.to_string())?;
    let results = parsed["results"].as_array().ok_or("missing results")?;
    if results.len() != targets.len() {
        return Err("unexpected result count".into());
    }
    for id in targets {
        let result = results
            .iter()
            .find(|r| r["device"] == id)
            .ok_or("missing target")?;
        let expected = if id == "offline-control" {
            ("unavailable", 0)
        } else {
            ("ok", 2)
        };
        if result["status"] != expected.0 || result["stepsRun"] != expected.1 {
            return Err(format!("unexpected result: {result}"));
        }
    }
    println!(
        "QA matrix_ms={} ok={} unavailable=1",
        start.elapsed().as_millis(),
        ids.len()
    );
    Ok(())
}

#[tokio::test]
async fn close_apk_account_never_falls_back_to_shared_host() {
    let tmp = tempfile::tempdir().unwrap();
    let st = sandbox(tmp.path());
    let pkg = "com.example.game";
    st.svc.store.upsert_mobile_apk(&mut storage_core::store::MobileAPK {
        package: pkg.into(),
        label: "Game".into(),
        ..Default::default()
    }).unwrap();
    let mut account = MobileDevice {
        id: uuid::Uuid::new_v4().to_string(),
        name: "Test account".into(),
        driver: "avo".into(),
        platform: "android".into(),
        apk_package: pkg.into(),
        ..Default::default()
    };
    st.svc.store.create_mobile_device(&mut account).unwrap();
    for (args, expected) in [
        (json!({"package":pkg}), "device is required"),
        (json!({"package":"com.example.other", "device":account.id}), "does not match"),
        (json!({"package":pkg, "device":account.id}), "APK account is not running"),
    ] {
        let err = dispatch_tool(&st, "close_apk_account", &args).await.unwrap_err();
        assert!(err.contains(expected), "{err}");
    }
    let tools = super::tool_definitions();
    let close = tools.iter().find(|t| t["name"] == "close_apk_account").unwrap();
    assert!(close["inputSchema"]["required"].as_array().unwrap().contains(&json!("device")));
    let shared = dispatch_tool(&st, "close_apk", &json!({"package":pkg})).await.unwrap_err();
    assert!(shared.contains("APK host is not running"));
}

#[tokio::test]
#[ignore = "requires ANYPROFILE_AVO_DIR and two disposable VMs"]
async fn close_apk_account_only_stops_selected_vm() -> Result<(), String> {
    assert!(std::env::var_os("ANYPROFILE_AVO_DIR").is_some());
    let tmp = tempfile::tempdir().unwrap();
    let st = sandbox(tmp.path());
    let pkg = "com.android.settings";
    st.svc.store.upsert_mobile_apk(&mut storage_core::store::MobileAPK {
        package: pkg.into(),
        label: "Settings".into(),
        ..Default::default()
    }).map_err(|e| e.to_string())?;
    let ids = [uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string()];
    let result = async {
        for id in &ids {
            let mut row = MobileDevice {
                id: id.clone(), name: format!("QA {id}"), driver: "avo".into(),
                platform: "android".into(), apk_package: pkg.into(), ram_mb: 2048, cpus: 2,
                ..Default::default()
            };
            st.svc.store.create_mobile_device(&mut row).map_err(|e| e.to_string())?;
            st.svc.avo.start_with_options(&Device::from(&row), None, StartOptions {
                headless: true, ..Default::default()
            }).await?;
            let adb = st.svc.avo.adb_for(id).ok_or("no adb")?;
            adb.wait_boot(mobile_engine::adb::BOOT_TIMEOUT).await?;
            adb.shell("am start -W -a android.settings.SETTINGS", Duration::from_secs(30)).await?;
            if !mobile_engine::control::Control::new(&adb).is_foreground(pkg).await? {
                return Err("Settings not focused before close".into());
            }
        }
        dispatch_tool(&st, "close_apk_account", &json!({
            "device":ids[0], "package":pkg, "stop_host":true
        })).await?;
        if st.svc.avo.is_running_or_starting(&ids[0]) {
            return Err("selected VM still running".into());
        }
        let other = st.svc.avo.adb_for(&ids[1]).ok_or("other VM was stopped")?;
        if !mobile_engine::control::Control::new(&other).is_foreground(pkg).await? {
            return Err("other app lost focus".into());
        }
        Ok(())
    }.await;
    st.svc.avo.stop_all().await;
    result
}

#[tokio::test]
async fn matrix_dispatch_handles_unavailable_and_duplicate_ids() {
    let tmp = tempfile::tempdir().unwrap();
    let st = sandbox(tmp.path());
    check_matrix(&st, &[]).await.unwrap();
    let args = json!({"name":"qa","devices":["a","a"]});
    assert!(
        dispatch_tool(&st, "hivemind_run_skill", &args)
            .await
            .is_err()
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore = "requires ANYPROFILE_AVO_DIR and disposable local VM capacity"]
async fn anyvmm_mobile_smoke() -> Result<(), String> {
    let count = std::env::var("QA_VM_COUNT")
        .unwrap_or_else(|_| "1".into())
        .parse::<usize>()
        .unwrap();
    assert!(matches!(count, 1 | 3 | 5 | 10));
    assert!(std::env::var_os("ANYPROFILE_AVO_DIR").is_some());
    let tmp = tempfile::tempdir().unwrap();
    let st = sandbox(tmp.path());
    let svc = &st.svc;
    let mut devices = Vec::new();
    for n in 0..count {
        let mut row = MobileDevice {
            id: uuid::Uuid::new_v4().to_string(),
            name: format!("QA {n}"),
            driver: "avo".into(),
            platform: "android".into(),
            ram_mb: 2048,
            cpus: 2,
            ..Default::default()
        };
        svc.store
            .create_mobile_device(&mut row)
            .map_err(|e| e.to_string())?;
        devices.push(Device::from(&row));
    }
    let result = async {
        let start = Instant::now();
        let boots = join_all(devices.iter().map(|device| async {
            svc.avo
                .start_with_options(
                    device,
                    None,
                    StartOptions {
                        headless: true,
                        ..Default::default()
                    },
                )
                .await?;
            let adb = svc.avo.adb_for(&device.id).ok_or("no adb")?;
            if let Err(err) = adb.wait_boot(mobile_engine::adb::BOOT_TIMEOUT).await {
                let status = adb
                    .shell(
                        "getprop sys.boot_completed; getprop init.svc.bootanim",
                        Duration::from_secs(4),
                    )
                    .await;
                return Err(format!("{}: {err}, boot state={status:?}", device.name));
            }
            println!("QA {} boot_ms={}", device.name, start.elapsed().as_millis());
            Ok::<_, String>(start.elapsed().as_millis())
        }))
        .await
        .into_iter()
        .collect::<Result<Vec<_>, _>>()?;
        println!("QA ready_ms={boots:?}");
        let ids = devices.iter().map(|d| d.id.clone()).collect::<Vec<_>>();
        // Early boots can idle behind NotificationShade while the last QA device starts.
        for result in join_all(ids.iter().map(|id| async move {
            let adb = svc.avo.adb_for(id).ok_or("no adb")?;
            adb.shell(
                "input keyevent KEYCODE_WAKEUP && wm dismiss-keyguard && cmd statusbar collapse",
                Duration::from_secs(12),
            )
            .await
            .map_err(|err| format!("Prepare QA display on {id}: {err}"))
        }))
        .await
        {
            result?;
        }
        let tick = Instant::now();
        for frame in join_all(ids.iter().map(|id| svc.mobile_thumbnail(id, String::new()))).await {
            if !frame?.1.starts_with("data:image/jpeg;base64,") {
                return Err("invalid thumbnail".into());
            }
        }
        println!("QA grid_ms={}", tick.elapsed().as_millis());
        check_matrix(&st, &ids).await?;
        let args = json!({"device":ids[0],"steps":[{"op":"wait","ms":150},{"op":"wait","ms":10}]});
        let (chunk, ()) = tokio::join!(biased;
            dispatch_tool(&st, "vm_execute_chunk", &args),
            async {
                svc.realtime.set_manual_control(&ids[0], true);
                svc.realtime.set_manual_control(&ids[0], false);
            }
        );
        let outcome: Value = serde_json::from_str(chunk?[0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(outcome["cancelled"], true);
        assert_eq!(outcome["executed"], 1);
        let tick = Instant::now();
        let snap = dispatch_tool(
            &st,
            "device_snapshot",
            &json!({"device":ids[0], "format":"xml"}),
        )
        .await?;
        if !snap[0]["text"]
            .as_str()
            .is_some_and(|xml| xml.contains("<hierarchy"))
        {
            return Err("invalid snapshot".into());
        }
        println!("QA snapshot_ms={}", tick.elapsed().as_millis());
        let tick = Instant::now();
        let budget = Duration::from_secs(30);
        let launches = join_all(ids.iter().map(|id| async move {
            let adb = svc.avo.adb_for(id).ok_or("no adb")?;
            let status = adb
                .shell("am start -W -a android.settings.SETTINGS", budget)
                .await
                .map_err(|err| format!("Settings on {id}: {err}"))?;
            if !status.lines().any(|line| line.trim() == "Status: ok") {
                return Err(format!("Settings launch failed on {id}"));
            }
            let control = mobile_engine::control::Control::new(&adb);
            control
                .wait_for_foreground("com.android.settings", budget.saturating_sub(tick.elapsed()))
                .await
                .map_err(|err| format!("Settings focus on {id}: {err}"))?;
            let elapsed = tick.elapsed();
            if elapsed > budget {
                return Err(format!("Settings not in foreground within 30s on {id}"));
            }
            Ok(elapsed.as_millis())
        }))
        .await
        .into_iter()
        .collect::<Result<Vec<_>, String>>()?;
        println!("QA settings_ms={launches:?}");
        if let Some(apk) = std::env::var_os("QA_AURORA_APK") {
            let adb = svc.avo.adb_for(&ids[0]).ok_or("no adb")?;
            adb.install_package(std::path::Path::new(&apk)).await?;
            let control = mobile_engine::control::Control::new(&adb);
            control.launch_app(mobile_engine::adb::AURORA_PKG, "").await?;
            println!("QA Aurora Store retained foreground focus");
            control.stop_app(mobile_engine::adb::AURORA_PKG).await?;
        }
        Ok(())
    }
    .await;
    svc.avo.stop_all().await;
    assert!(svc.avo.running_devices().is_empty());
    result
}
