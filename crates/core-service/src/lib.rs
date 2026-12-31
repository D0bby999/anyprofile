// SPDX-License-Identifier: AGPL-3.0-or-later

//! Core application services: profiles, proxies, APK catalog/store, mobile orchestration, backups, Pro licensing, and updater.

pub mod dto;
pub mod ops;
pub mod frame_delta;
mod mobile_preview;
pub mod pro;
pub mod service;
pub mod updater;

pub use dto::*;
pub use service::CoreService;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use storage_core::store::ProfileFilter;
    use storage_core::{Dirs, MemorySecretStore, Store};
    use tempfile::tempdir;

    use crate::{CoreService, NewProfile};

    #[tokio::test]
    async fn concurrent_launches_queue_only_on_the_same_device() {
        use futures_util::FutureExt;
        let tmp = tempdir().unwrap();
        let dirs = Dirs::new(tmp.path());
        dirs.ensure().unwrap();
        let store = Arc::new(Store::open(dirs.db(), dirs.backups()).unwrap());
        let svc = CoreService::new(store, Arc::new(MemorySecretStore::new()), dirs, "test", None, None);
        let first = svc.lock_mobile_launch("a").await;
        let mut next = std::pin::pin!(svc.lock_mobile_launch("a"));
        assert!(next.as_mut().now_or_never().is_none());
        let _independent = svc.lock_mobile_launch("b").now_or_never().unwrap();
        drop(first);
        assert!(next.now_or_never().is_some());
    }

    #[test]
    fn core_service_profiles_proxies_apk_accounts_and_tokens() {
        let tmp = tempdir().unwrap();
        let dirs = Dirs::new(tmp.path());
        dirs.ensure().unwrap();
        let st = Arc::new(Store::open(dirs.db(), dirs.backups()).unwrap());
        let sec = Arc::new(MemorySecretStore::new());
        let svc = CoreService::new(st, sec, dirs, "2.0.3", None, None);

        let p = svc
            .create_profile(&NewProfile {
                name: "Creator #1".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(p.serial, 1);
        assert_eq!(svc.resolve_profile_id("#1").unwrap(), p.id);
        assert_eq!(svc.resolve_profile_id("creator #1").unwrap(), p.id);

        let page = svc
            .list_profiles_page(ProfileFilter::default(), 20, 0)
            .unwrap();
        assert_eq!(page.total, 1);
        assert_eq!(page.rows[0].state, "stopped");

        // Verify APK multi-account requires Pro at CoreService level, then creates phone-sized 780x1688 @ 320 dpi afk accounts.
        let mut apk = storage_core::store::MobileAPK {
            package: "com.igg.android.lordsmobile".into(),
            label: "Lords Mobile".into(),
            ..Default::default()
        };
        svc.store.upsert_mobile_apk(&mut apk).unwrap();
        assert!(
            svc.clone_apk_to_mobile("com.igg.android.lordsmobile", "LordsMobile", 2, true, "fresh", false)
                .is_err()
        );
        svc.secrets
            .set(crate::pro::PRO_VAULT, crate::pro::PRO_ACCOUNT_LICENSE, b"APRO-TEST-1234-5678")
            .unwrap();
        svc.store
            .set_setting("pro_state", r#"{"state":"active"}"#)
            .unwrap();
        let cloned = svc
            .clone_apk_to_mobile("com.igg.android.lordsmobile", "LordsMobile", 2, true, "fresh", false)
            .unwrap();
        assert_eq!(cloned.len(), 2);
        assert_eq!(cloned[0].screen_w, crate::service::DEFAULT_MOBILE_SCREEN_W);
        assert_eq!(cloned[0].screen_h, crate::service::DEFAULT_MOBILE_SCREEN_H);
        assert_eq!(cloned[0].density, crate::service::DEFAULT_MOBILE_DENSITY);

        // Legacy APK accounts/host (480x854, 540x1170, 720x1280) normalize to default mobile screen size,
        // while a regular mobile device with a user-chosen size is untouched.
        let mut legacy_apk = storage_core::store::MobileDevice {
            id: "legacy-apk".into(),
            apk_package: "com.example.game".into(),
            screen_w: 480,
            screen_h: 854,
            density: 180,
            ..Default::default()
        };
        assert!(crate::service::normalize_legacy_apk_screen(&mut legacy_apk));
        assert_eq!(legacy_apk.screen_w, crate::service::DEFAULT_MOBILE_SCREEN_W);
        assert_eq!(legacy_apk.screen_h, crate::service::DEFAULT_MOBILE_SCREEN_H);
        assert_eq!(legacy_apk.density, crate::service::DEFAULT_MOBILE_DENSITY);

        let mut custom_mobile = storage_core::store::MobileDevice {
            id: "custom-mob".into(),
            screen_w: 540,
            screen_h: 1170,
            density: 220,
            ..Default::default()
        };
        assert!(!crate::service::normalize_legacy_apk_screen(&mut custom_mobile));
        assert_eq!(custom_mobile.screen_w, 540);
        assert_eq!(custom_mobile.screen_h, 1170);
        assert_eq!(cloned[0].density, 320);
        assert_eq!(cloned[0].preset, "afk");

        // Preserve legacy Go v2.0.x API token stored under account "app".
        svc.secrets
            .set(storage_core::secrets::SERVICE_API_TOKEN, "app", b"legacy_go_tok")
            .unwrap();
        assert_eq!(svc.ensure_api_token().unwrap(), "legacy_go_tok");
        let rotated = svc.rotate_api_token().unwrap();
        assert!(rotated.starts_with("ap_"));
        assert_eq!(svc.ensure_api_token().unwrap(), rotated);
        assert_eq!(
            svc.secrets
                .get(storage_core::secrets::SERVICE_API_TOKEN, "app")
                .unwrap(),
            rotated.as_bytes()
        );
    }

    #[test]
    fn dto_contracts_bulk_duplicate_proxy_and_purge_invariants() {
        let tmp = tempdir().unwrap();
        let dirs = Dirs::new(tmp.path());
        dirs.ensure().unwrap();
        let st = Arc::new(Store::open(dirs.db(), dirs.backups()).unwrap());
        let sec = Arc::new(MemorySecretStore::new());
        let svc = CoreService::new(st, sec, dirs.clone(), "2.0.3", None, None);

        // Seed 3 checked proxies so BulkCreate / DuplicateProfile can assign distinct proxies.
        for i in 1..=3 {
            let mut px = storage_core::store::Proxy {
                id: format!("px{i}"),
                label: format!("Proxy {i}"),
                scheme: "socks5".into(),
                host: format!("10.0.0.{i}"),
                port: 1080,
                exit_ip: format!("198.51.100.{i}"),
                country: "US".into(),
                timezone: "America/New_York".into(),
                checked_at: "2026-01-01T00:00:00Z".into(),
                ..Default::default()
            };
            svc.store.create_proxy(&mut px).unwrap();
            svc.store.save_proxy_check(&px).unwrap();
            svc.secrets
                .set(storage_core::secrets::SERVICE_PROXY, &px.id, b"keep-me-secret")
                .unwrap();
        }

        // UpdateProxy omitting password MUST NOT wipe the stored password.
        let meta: crate::ProxyMeta =
            serde_json::from_value(serde_json::json!({"label": "Renamed 1", "note": "n", "expiresOn": ""}))
                .unwrap();
        svc.update_proxy("px1", &meta).unwrap();
        assert_eq!(
            svc.secrets
                .get(storage_core::secrets::SERVICE_PROXY, "px1")
                .unwrap(),
            b"keep-me-secret"
        );

        // Defaults deserialize with "proxy" field (matches frontend api-types.ts).
        let defs: crate::Defaults = serde_json::from_value(
            serde_json::json!({"engine": "anybrowser", "site": "meta", "proxy": "auto", "onOpen": "start"}),
        )
        .unwrap();
        svc.set_defaults(&defs).unwrap();
        let defs_json = serde_json::to_value(svc.defaults()).unwrap();
        assert_eq!(defs_json["proxy"], "auto");

        // BulkCreate allocates distinct proxies and fresh seeds.
        let bulk = svc
            .create_profiles(&crate::BulkCreate {
                engine: "anybrowser".into(),
                base_name: "Shop".into(),
                count: 2,
                proxy: "auto".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(bulk.len(), 2);
        assert_ne!(bulk[0].proxy_id, bulk[1].proxy_id);
        assert_ne!(bulk[0].seed_hex, bulk[1].seed_hex);
        assert_eq!(bulk[0].timezone, "America/New_York");

        // DuplicateProfile allocates a distinct free proxy & fresh seed.
        let dups = svc
            .duplicate_profile_full(&crate::DuplicateInput {
                source_id: bulk[0].id.clone(),
                base_name: "Clone".into(),
                count: 1,
                proxy: "auto".into(),
                engine: "anybrowser".into(),
            })
            .unwrap();
        assert_eq!(dups.len(), 1);
        assert_ne!(dups[0].proxy_id, bulk[0].proxy_id);
        assert_ne!(dups[0].seed_hex, bulk[0].seed_hex);

        // ProfilePage JSON has "rows", ProfileRow has "proxyExitIp"/"stateError"/"flags"/"position".
        let page_json =
            serde_json::to_value(svc.list_profiles_page(ProfileFilter::default(), 10, 0).unwrap())
                .unwrap();
        assert!(page_json["rows"].is_array());
        assert!(
            page_json["rows"][0]["proxyExitIp"]
                .as_str()
                .unwrap_or_default()
                .starts_with("198.51.100.")
        );
        assert!(page_json["rows"][0]["flags"].is_array());

        // ProxyRow JSON has "assignable" and "expiry".
        let proxies_json = serde_json::to_value(svc.list_proxies().unwrap()).unwrap();
        assert_eq!(proxies_json[0]["assignable"], true);

        // Active profile cannot be purged or deleted via delete_orphans.
        std::fs::create_dir_all(dirs.profile(&bulk[0].id)).unwrap();
        svc.delete_orphans(std::slice::from_ref(&bulk[0].id)).unwrap();
        assert!(dirs.profile(&bulk[0].id).exists());
        assert!(svc.purge_profile(&bulk[0].id).is_err());

        // Trash then purge succeeds and cleans profile dir + account secrets.
        svc.set_account_password(&bulk[0].id, "meta", "hunter2").unwrap();
        svc.trash_profile(&bulk[0].id).unwrap();
        svc.purge_profile(&bulk[0].id).unwrap();
        assert!(!dirs.profile(&bulk[0].id).exists());

        // TotpCode JSON uses "secondsLeft".
        svc.set_totp(&bulk[1].id, "meta", "JBSWY3DPEHPK3PXP").unwrap();
        let totp_json = serde_json::to_value(svc.totp_code(&bulk[1].id, "meta").unwrap()).unwrap();
        assert!(totp_json["secondsLeft"].as_i64().unwrap() > 0);

        // StorageInfo orphans are {id, bytes} objects.
        std::fs::create_dir_all(dirs.profile("orphan-xyz")).unwrap();
        std::fs::write(dirs.profile("orphan-xyz").join("a.bin"), vec![1u8; 64]).unwrap();
        let storage_json = serde_json::to_value(svc.storage_info()).unwrap();
        assert_eq!(storage_json["orphans"][0]["id"], "orphan-xyz");
        assert!(storage_json["orphans"][0]["bytes"].as_i64().unwrap() >= 64);
        assert!(storage_json["apkCacheBytes"].is_number());
        assert!(storage_json["logsBytes"].is_number());
        assert!(storage_json["mobileRuntimeBytes"].is_number());
    }

    #[test]
    fn encrypted_apbackup1_roundtrip_and_apk_isolation() {
        let tmp1 = tempdir().unwrap();
        let dirs1 = Dirs::new(tmp1.path());
        dirs1.ensure().unwrap();
        let st1 = Arc::new(Store::open(dirs1.db(), dirs1.backups()).unwrap());
        let sec1 = Arc::new(MemorySecretStore::new());
        let svc1 = CoreService::new(st1, sec1, dirs1, "2.0.3", None, None);

        let p = svc1
            .create_profile(&NewProfile {
                name: "VaultTest".into(),
                ..Default::default()
            })
            .unwrap();
        svc1.set_account_password(&p.id, "github", "SuperSecretPass!99")
            .unwrap();

        let bak_path = tmp1.path().join("test.apbackup");
        assert!(svc1.export_backup(&bak_path, "short").is_err());
        let exp = svc1.export_backup(&bak_path, "StrongPassphrase123").unwrap();
        assert_eq!(exp.profiles, 1);
        assert_eq!(exp.accounts, 1);

        // Ensure archive starts with APBACKUP1\n and does NOT contain plaintext password.
        let raw = std::fs::read(&bak_path).unwrap();
        assert!(raw.starts_with(b"APBACKUP1\n"));
        assert!(!raw.windows(18).any(|w| w == b"SuperSecretPass!99"));

        // Import into a brand-new instance: wrong password fails, right password restores profile + secret.
        let tmp2 = tempdir().unwrap();
        let dirs2 = Dirs::new(tmp2.path());
        dirs2.ensure().unwrap();
        let st2 = Arc::new(Store::open(dirs2.db(), dirs2.backups()).unwrap());
        let sec2 = Arc::new(MemorySecretStore::new());
        let svc2 = CoreService::new(st2, sec2, dirs2, "2.0.3", None, None);

        assert!(svc2.import_backup(&bak_path, "WrongPassphrase999").is_err());
        let imp = svc2.import_backup(&bak_path, "StrongPassphrase123").unwrap();
        assert_eq!(imp.profiles, 1);
        assert_eq!(
            svc2.get_account_password(&p.id, "github").unwrap(),
            "SuperSecretPass!99"
        );

        // APK Host isolation & package name shell-injection guard.
        assert!(CoreService::validate_package_name("com.a;rm -rf /").is_err());
        assert!(CoreService::validate_package_name("com.igg.android.lordsmobile").is_ok());
        let mut apk = storage_core::store::MobileAPK {
            package: "com.igg.android.lordsmobile".into(),
            label: "Lords Mobile".into(),
            ..Default::default()
        };
        svc2.store.upsert_mobile_apk(&mut apk).unwrap();
        svc2.secrets
            .set(crate::pro::PRO_VAULT, crate::pro::PRO_ACCOUNT_LICENSE, b"APRO-TEST-1234-5678")
            .unwrap();
        svc2.store
            .set_setting("pro_state", r#"{"state":"active"}"#)
            .unwrap();
        let cloned = svc2
            .clone_apk_to_mobile("com.igg.android.lordsmobile", "Lords", 2, true, "fresh", false)
            .unwrap();
        assert_eq!(cloned.len(), 2);
        // Cloned APK accounts must NEVER be mistaken for the shared APK Host!
        assert!(svc2.apk_host_device_id().is_none());
        // Cloned APK accounts must NOT pollute ListMobileDevices, and MUST appear in ListAPKAccounts with "package".
        assert!(svc2.list_mobile_devices(&ProfileFilter::default()).unwrap().is_empty());
        let apk_accs_json =
            serde_json::to_value(svc2.list_apk_accounts("com.igg.android.lordsmobile").unwrap())
                .unwrap();
        assert_eq!(apk_accs_json.as_array().unwrap().len(), 2);
        assert_eq!(apk_accs_json[0]["package"], "com.igg.android.lordsmobile");
    }

    #[tokio::test]
    async fn media_download_blocks_argument_injection() {
        let tmp = tempdir().unwrap();
        let dirs = Dirs::new(tmp.path());
        dirs.ensure().unwrap();
        let st = Arc::new(Store::open(dirs.db(), dirs.backups()).unwrap());
        let sec = Arc::new(MemorySecretStore::new());
        let svc = CoreService::new(st, sec, dirs, "2.0.3", None, None);

        let err = svc
            .download_media(&crate::MediaDownloadRequest {
                url: "--exec id".into(),
                ..Default::default()
            })
            .await
            .unwrap_err();
        assert!(err.contains("http"));

        // Pro gate blocks Mobile/APK mutations when no Pro certificate is present.
        assert!(svc.require_pro().is_err());

        // Macro recorder converts pointer down/up into tap and swipe steps with coordinates & duration.
        svc.start_macro_record("dev1", "Farm");
        svc.record_macro_input(
            "dev1",
            &mobile_engine::types::ViewInputEvent {
                kind: "touch".into(),
                phase: "down".into(),
                rx: 0.2,
                ry: 0.3,
                ..Default::default()
            },
        );
        svc.record_macro_input(
            "dev1",
            &mobile_engine::types::ViewInputEvent {
                kind: "touch".into(),
                phase: "up".into(),
                rx: 0.8,
                ry: 0.3,
                ..Default::default()
            },
        );
        let script = svc.stop_macro_record().unwrap();
        assert_eq!(script.steps.len(), 1);
        assert_eq!(script.steps[0].kind, "swipe");
        assert_eq!(script.steps[0].rx, Some(0.2));
        assert_eq!(script.steps[0].rx2, Some(0.8));

        // Signed updater Ed25519 verification & semver prerelease ordering.
        assert!(CoreService::semver_newer("2.1.0", "2.0.3"));
        assert!(CoreService::semver_newer("2.1.0", "2.1.0-beta.1"));
        assert!(CoreService::semver_newer("2.1.0-beta.2", "2.1.0-beta.1"));
        assert!(!CoreService::semver_newer("2.1.0-beta.1", "2.1.0"));

        use base64::Engine as _;
        use ring::signature::{Ed25519KeyPair, KeyPair};
        let seed = [7u8; 32];
        let kp = Ed25519KeyPair::from_seed_unchecked(&seed).unwrap();
        let pub_b = kp.public_key().as_ref();
        let sha = "a".repeat(64);
        let msg = crate::updater::signed_asset_message("2.1.0", "darwin-arm64", &sha);
        let sig_b64 = base64::engine::general_purpose::STANDARD.encode(kp.sign(&msg).as_ref());
        assert!(
            crate::updater::verify_asset_sig_with_key(pub_b, "2.1.0", "darwin-arm64", &sha, &sig_b64)
                .is_ok()
        );
        assert!(
            crate::updater::verify_asset_sig_with_key(pub_b, "2.1.1", "darwin-arm64", &sha, &sig_b64)
                .is_err()
        );
        let eng_raw = br#"[ { "engine": "anybrowser", "version": "0.5.1.159" } ]"#;
        let emsg = crate::updater::engines_signed_message(eng_raw);
        let esig = base64::engine::general_purpose::STANDARD.encode(kp.sign(&emsg).as_ref());
        assert!(crate::updater::verify_engines_with_key(pub_b, eng_raw, &esig).is_ok());
        assert!(crate::updater::verify_engines_with_key(pub_b, b"[]", &esig).is_err());

        // APK host helpers must return real errors when host is stopped (never fake success),
        // and empty device_id in list_uncataloged_apks must resolve cleanly without panicking.
        assert!(svc.close_apk("com.example.game", false).await.is_err());
        assert!(svc.clear_apk_storage("com.example.game", true).await.is_err());
        assert!(svc.list_uncataloged_apks("").await.unwrap().is_empty());
    }
}
