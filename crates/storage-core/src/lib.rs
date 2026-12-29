// SPDX-License-Identifier: AGPL-3.0-or-later

//! Persistent storage, encrypted secrets vault, paths, error types, and TOTP.

pub mod error;
pub mod paths;
pub mod secrets;
pub mod store;
pub mod totp;

pub use error::{AppError, Result, StorageError};
pub use paths::Dirs;
pub use secrets::{MemorySecretStore, SecretStore, Vault};
pub use store::Store;

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use tempfile::tempdir;

    use crate::error::StorageError;
    use crate::paths::Dirs;
    use crate::secrets::{MemorySecretStore, SERVICE_API_TOKEN, SERVICE_PROXY, SecretStore, Vault};
    use crate::store::{
        MobileAPK, MobileDevice, Profile, ProfileFilter, Proxy, Store, fold_search,
    };
    use crate::totp;

    #[test]
    fn fresh_db_runs_all_38_migrations_and_crud() {
        let dir = tempdir().unwrap();
        let dirs = Dirs::new(dir.path());
        dirs.ensure().unwrap();
        let st = Store::open(dirs.db(), dirs.backups()).unwrap();
        assert_eq!(st.schema_version().unwrap(), 38);

        let mut px = Proxy {
            id: "px1".into(),
            label: "SG".into(),
            scheme: "socks5".into(),
            host: "127.0.0.1".into(),
            port: 1080,
            ..Default::default()
        };
        st.create_proxy(&mut px).unwrap();

        let mut p = Profile {
            id: "p1".into(),
            name: "Châu Đại Profile".into(),
            engine: "anybrowser".into(),
            engine_version: "1.0.0".into(),
            persona_id: "mac-arm64".into(),
            seed_hex: "deadbeef".into(),
            platform: "darwin".into(),
            proxy_id: "px1".into(),
            tags: vec!["work".into()],
            ..Default::default()
        };
        st.create_profile(&mut p).unwrap();
        assert_eq!(p.serial, 1);

        // Verify Vietnamese diacritics + đ folding via anyprofile_fold SQLite UDF.
        assert_eq!(fold_search("Châu Đại"), "chau dai");
        let found = st
            .list_profiles(&ProfileFilter {
                query: "chau dai".into(),
                ..Default::default()
            })
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id, "p1");

        let mut apk = MobileAPK {
            package: "com.igg.android.lordsmobile".into(),
            label: "Lords Mobile".into(),
            abis: vec!["arm64-v8a".into()],
            ..Default::default()
        };
        st.upsert_mobile_apk(&mut apk).unwrap();
        assert_eq!(st.list_mobile_apks().unwrap().len(), 1);

        let mut dev = MobileDevice {
            id: "m1".into(),
            name: "LordsMobile #1".into(),
            driver: "avo".into(),
            platform: "android".into(),
            ram_mb: 3072,
            cpus: 2,
            screen_w: 480,
            screen_h: 854,
            density: 180,
            apk_package: "com.igg.android.lordsmobile".into(),
            ..Default::default()
        };
        st.create_mobile_device(&mut dev).unwrap();
        assert_eq!(dev.serial, 1);
        let got = st.get_mobile_device("m1").unwrap();
        assert_eq!(got.screen_w, 480);
        assert_eq!(got.apk_package, "com.igg.android.lordsmobile");
    }

    #[test]
    fn vault_roundtrip_move_in_and_key_lost() {
        let dir = tempdir().unwrap();
        let vpath = dir.path().join("secrets.vault");
        let mem = MemorySecretStore::new();
        mem.set(SERVICE_PROXY, "px1", b"hunter2").unwrap();

        let v1 = Vault::new(&vpath, mem);
        v1.move_in().unwrap();
        assert_eq!(v1.get(SERVICE_PROXY, "px1").unwrap(), b"hunter2");
        v1.set(SERVICE_API_TOKEN, "local", b"tok-123").unwrap();

        // Missing key when vault file exists must return VaultKeyLost (never overwrite).
        let empty_mem = MemorySecretStore::new();
        let v_lost = Vault::new(&vpath, empty_mem);
        assert!(matches!(v_lost.unlock(), Err(StorageError::VaultKeyLost)));
    }

    #[test]
    fn totp_rfc6238_vector() {
        // RFC 6238 test vector for SHA1: "12345678901234567890" -> GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ
        let key = totp::parse_secret("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ").unwrap();
        let (code, rem) = totp::code(&key, 59);
        assert_eq!(code, "287082");
        assert_eq!(rem, 1);

        let uri = "otpauth://totp/Example:alice@google.com?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Example";
        assert_eq!(totp::parse_secret(uri).unwrap(), key);
    }

    #[test]
    fn golden_compat_opens_real_user_db_copy_without_migrating() {
        let real_db = dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("/tmp"))
            .join("AnyProfile")
            .join("anyprofile.db");
        if !real_db.exists() {
            return;
        }
        let tmp = tempdir().unwrap();
        let copy_db = tmp.path().join("anyprofile.db");
        std::fs::copy(&real_db, &copy_db).unwrap();
        for suffix in ["-wal", "-shm"] {
            let src = PathBuf::from(format!("{}{}", real_db.display(), suffix));
            if src.exists() {
                let _ = std::fs::copy(&src, format!("{}{}", copy_db.display(), suffix));
            }
        }

        let st = Store::open(&copy_db, tmp.path().join("backups")).unwrap();
        assert_eq!(st.schema_version().unwrap(), 38);
        let profiles = st.list_profiles(&ProfileFilter::default()).unwrap();
        let proxies = st.list_proxies().unwrap();
        let devices = st.list_mobile_devices(&ProfileFilter::default()).unwrap();
        let apks = st.list_mobile_apks().unwrap();
        assert!(
            !profiles.is_empty() || !devices.is_empty() || !proxies.is_empty() || !apks.is_empty()
        );
    }
}
