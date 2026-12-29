// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EngineMeta {
    #[serde(default, skip_serializing_if = "is_zero_i32")]
    pub hwc: i32,
    #[serde(default, rename = "memGiB", skip_serializing_if = "is_zero_i32")]
    pub mem_gib: i32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub canvas_noise: bool,
}

fn is_zero_i32(v: &i32) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub login: String,
    #[serde(default)]
    pub has_password: bool,
    #[serde(default)]
    pub has_totp: bool,
    #[serde(skip)]
    pub secret_key: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub engine_version: String,
    #[serde(default)]
    pub engine_meta: EngineMeta,
    #[serde(default)]
    pub persona_id: String,
    #[serde(default)]
    pub seed_hex: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub languages: String,
    #[serde(default)]
    pub ui_locale: String,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
    #[serde(default)]
    pub sites: Vec<String>,
    #[serde(default)]
    pub serial: i32,
    #[serde(default)]
    pub accounts: Vec<Account>,
    #[serde(default)]
    pub extensions: Vec<String>,
    #[serde(default)]
    pub fp_verdict: String,
    #[serde(default)]
    pub fp_diff: Vec<String>,
    #[serde(default)]
    pub fp_checked_at: String,
    #[serde(default)]
    pub machine: String,
    #[serde(default)]
    pub start_url: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub cdp_next_launch: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub last_open_at: String,
    #[serde(default)]
    pub deleted_at: String,
    #[serde(default)]
    pub folder_id: String,
}

impl Profile {
    pub fn start_urls(&self) -> Vec<String> {
        self.start_url
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(ToOwned::to_owned)
            .collect()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProfileFilter {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub tag: String,
    #[serde(default)]
    pub trashed: bool,
    #[serde(default)]
    pub limit: i32,
    #[serde(default)]
    pub offset: i32,
    #[serde(default)]
    pub folder_id: String,
    #[serde(default)]
    pub unfiled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Proxy {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub scheme: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: i32,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub exit_ip: String,
    #[serde(default)]
    pub country: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub exit_ip6: String,
    #[serde(default)]
    pub timezone6: String,
    #[serde(default)]
    pub lat: Option<f64>,
    #[serde(default)]
    pub lon: Option<f64>,
    #[serde(default)]
    pub rotating: bool,
    #[serde(default)]
    pub checked_at: String,
    #[serde(default)]
    pub failed_at: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub expires_on: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Folder {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub sort_order: i32,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub profile_id: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub engine_version: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub started_at: String,
    #[serde(default)]
    pub stopped_at: String,
    #[serde(default)]
    pub exit_ip: String,
    #[serde(default)]
    pub exit_country: String,
    #[serde(default)]
    pub exit_tz: String,
    #[serde(default)]
    pub exit_error: String,
    #[serde(default)]
    pub exit_ip6: String,
    #[serde(default)]
    pub exit_tz6: String,
    #[serde(default)]
    pub checks: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    #[serde(default)]
    pub id: i64,
    #[serde(default)]
    pub profile_id: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub bytes: i64,
    #[serde(default)]
    pub file: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Template {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub sites: Vec<String>,
    #[serde(default)]
    pub proxy_note: String,
    #[serde(default)]
    pub languages: String,
    #[serde(default)]
    pub ui_locale: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub start_url: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub folder_id: String,
    #[serde(default)]
    pub builtin: bool,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CustomSite {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub start_url: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Extension {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub profiles: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Launch {
    pub profile_id: String,
    pub pid: i32,
    pub pid_start_time: String,
    pub relay_port: i32,
    pub cdp_port: i32,
    pub started_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MobileDevice {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub driver: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub driver_ref: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub ram_mb: i32,
    #[serde(default)]
    pub cpus: i32,
    #[serde(default)]
    pub preset: String,
    #[serde(default)]
    pub screen_w: i32,
    #[serde(default)]
    pub screen_h: i32,
    #[serde(default)]
    pub density: i32,
    #[serde(default)]
    pub with_gms: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub identity_json: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub play_protect_json: String,
    #[serde(skip)]
    pub apk_package: String,
    #[serde(default)]
    pub image_version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub serial: i32,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub last_open_at: String,
    #[serde(default)]
    pub backed_up_at: String,
    #[serde(default)]
    pub deleted_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MobileLaunch {
    pub device_id: String,
    pub pid: i32,
    pub pid_start_time: String,
    pub adb_port: i32,
    pub relay_port: i32,
    pub started_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct MobileAPK {
    #[serde(default)]
    pub package: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub version_name: String,
    #[serde(default)]
    pub version_code: i32,
    #[serde(default)]
    pub launch_activity: String,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub abis: Vec<String>,
    #[serde(default)]
    pub file_path: String,
    #[serde(default)]
    pub icon_data: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub identity_json: String,
    #[serde(default)]
    pub android_id: String,
    #[serde(default)]
    pub shortcut_path: String,
    #[serde(default)]
    pub installed_at: String,
    #[serde(default)]
    pub last_open_at: String,
    #[serde(default)]
    pub deleted_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergedAccount {
    pub secret_key: String,
    pub password: bool,
    pub totp: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MergeResult {
    pub profiles: Vec<String>,
    pub proxies: Vec<String>,
    pub extensions: Vec<String>,
    pub sites: Vec<String>,
    pub accounts: Vec<MergedAccount>,
    pub folders: Vec<String>,
    pub templates: Vec<String>,
    pub profiles_here: usize,
    pub proxies_here: usize,
}
