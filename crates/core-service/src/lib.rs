// SPDX-License-Identifier: AGPL-3.0-or-later

//! Core application services: profiles, proxies, APK catalog/store, mobile orchestration, backups, Pro licensing, and updater.

pub mod dto;
pub mod ops;
pub mod pro;
pub mod service;

pub use dto::*;
pub use service::CoreService;

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use storage_core::store::ProfileFilter;
    use storage_core::{Dirs, MemorySecretStore, Store};
    use tempfile::tempdir;

    use crate::{CoreService, NewProfile};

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
        assert_eq!(page.items[0].state, "stopped");

        // Verify APK multi-account defaults (Phase 1+2 Lords Mobile: 480x854 @ 180 dpi, afk preset)
        let mut apk = storage_core::store::MobileAPK {
            package: "com.igg.android.lordsmobile".into(),
            label: "Lords Mobile".into(),
            ..Default::default()
        };
        svc.store.upsert_mobile_apk(&mut apk).unwrap();
        let cloned = svc
            .clone_apk_to_mobile("com.igg.android.lordsmobile", "LordsMobile", 2, true)
            .unwrap();
        assert_eq!(cloned.len(), 2);
        assert_eq!(cloned[0].screen_w, 480);
        assert_eq!(cloned[0].screen_h, 854);
        assert_eq!(cloned[0].density, 180);
        assert_eq!(cloned[0].preset, "afk");

        let tok1 = svc.ensure_api_token().unwrap();
        assert!(tok1.starts_with("ap_"));
        assert_eq!(svc.ensure_api_token().unwrap(), tok1);
    }
}
