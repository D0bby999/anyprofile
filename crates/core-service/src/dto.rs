// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;

use browser_engine::engine;
use browser_engine::fingerprint;
use browser_engine::launcher;
use browser_engine::netproxy;
use serde::{Deserialize, Serialize};
use storage_core::store::{self, MobileDevice, Profile, Proxy, Session};

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileRow {
    #[serde(flatten)]
    pub profile: Profile,
    pub state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub mode: String,
    pub pid: i32,
    pub cdp_port: u16,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub proxy_label: String,
    #[serde(default)]
    pub proxy_country: String,
    #[serde(default)]
    pub last_exit_ip: String,
    #[serde(default)]
    pub last_exit_country: String,
    #[serde(default)]
    pub last_exit_error: String,
    #[serde(default)]
    pub ip_changed: bool,
    #[serde(default)]
    pub checks: Vec<fingerprint::Check>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilePage {
    pub items: Vec<ProfileRow>,
    pub total: i64,
    pub offset: i32,
    pub limit: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NewProfile {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub timezone: String,
    #[serde(default)]
    pub languages: String,
    #[serde(default)]
    pub ui_locale: String,
    #[serde(default)]
    pub sites: Vec<String>,
    #[serde(default)]
    pub start_url: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub folder_id: String,
    #[serde(default)]
    pub persona_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkCreate {
    #[serde(default)]
    pub base: NewProfile,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub proxy_ids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateInput {
    pub source_id: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub copy_data: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRow {
    #[serde(flatten)]
    pub proxy: Proxy,
    pub used_by: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyInput {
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
    pub password: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub expires_on: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyMeta {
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
    pub password: String,
    #[serde(default)]
    pub keep_password: bool,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub expires_on: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddProxyResult {
    pub proxy: Proxy,
    pub duplicate: bool,
    #[serde(default)]
    pub check_error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub added: usize,
    pub skipped: usize,
    pub errors: Vec<netproxy::ParsedLine>,
    pub proxies: Vec<Proxy>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FolderRow {
    #[serde(flatten)]
    pub folder: store::Folder,
    pub count: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SiteInput {
    pub name: String,
    pub domains: Vec<String>,
    #[serde(default)]
    pub start_url: String,
    #[serde(default)]
    pub color: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Defaults {
    pub engine: String,
    pub site: String,
    pub proxy_id: String,
    pub on_open: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiSettings {
    pub enabled: bool,
    pub port: u16,
    pub agent_manage: bool,
    pub agent_mute_audio: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotSettings {
    pub auto: bool,
    pub keep: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub total_bytes: i64,
    pub profiles_bytes: i64,
    pub engines_bytes: i64,
    pub mobile_bytes: i64,
    pub snapshots_bytes: i64,
    pub cache_bytes: i64,
    pub uploads_bytes: i64,
    pub free_bytes: i64,
    pub orphans: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current: String,
    pub latest: String,
    pub available: bool,
    pub auto: bool,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub checked_at: String,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhatsNew {
    pub show: bool,
    pub version: String,
    pub notes: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineRelease {
    pub version: String,
    pub chromium: String,
    pub date: String,
    pub notes: String,
    pub installed: bool,
    pub current: bool,
    pub problem: String,
    pub profiles: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileRow {
    #[serde(flatten)]
    pub device: MobileDevice,
    pub state: String,
    pub pid: i32,
    pub adb_port: u16,
    #[serde(default)]
    pub phase: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub proxy_label: String,
    #[serde(default)]
    pub proxy_country: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileInput {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub driver: String,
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
    #[serde(default)]
    pub identity_json: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub pinned: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileStart {
    pub device_id: String,
    pub pid: i32,
    pub adb_port: u16,
    pub state: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileAvailability {
    pub supported: bool,
    pub driver: String,
    pub runtime_ready: bool,
    pub image_ready: bool,
    pub engine_version: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStats {
    pub total_ram_mb: i64,
    pub used_ram_mb: i64,
    pub available_ram_mb: i64,
    pub cpu_percent: f64,
    pub cpu_cores: usize,
    pub running_devices: usize,
    pub afk_devices: usize,
    pub recommended_extra: usize,
    pub eco_mode: bool,
    pub perf_mode: String,
    pub focus_audio: bool,
    pub hotkeys_enabled: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BulkMobileResult {
    pub ok: usize,
    pub failed: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactDiskResult {
    pub before_bytes: i64,
    pub after_bytes: i64,
    pub saved_bytes: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkInput {
    pub file_path: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub install_now: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkUpdate {
    pub package: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub identity_json: String,
    #[serde(default)]
    pub android_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkHostInfo {
    pub ready: bool,
    pub running: bool,
    pub device_id: String,
    pub ram_mb: i32,
    pub cpus: i32,
    pub disk_bytes: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkHostConfig {
    pub ram_mb: i32,
    pub cpus: i32,
    pub with_gms: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkAccountRow {
    #[serde(flatten)]
    pub device: MobileDevice,
    pub apk_package: String,
    pub state: String,
    pub pid: i32,
    pub adb_port: u16,
    pub proxy_label: String,
    pub proxy_country: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProStatus {
    pub active: bool,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub paid_through: String,
    #[serde(default)]
    pub license_expires_at: String,
    #[serde(default)]
    pub grace_until: String,
    #[serde(default)]
    pub updates_through: String,
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub checked_at: String,
    #[serde(default)]
    pub error: String,
    #[serde(default)]
    pub offline: bool,
    #[serde(default)]
    pub test: bool,
    #[serde(default)]
    pub waiting: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProAccountStatus {
    pub signed_in: bool,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub tier: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpCode {
    pub code: String,
    pub remaining: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResult {
    pub path: String,
    pub profiles: usize,
    pub proxies: usize,
    pub bytes: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CookieImport {
    pub imported: usize,
    pub skipped: usize,
    pub domains: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    #[serde(flatten)]
    pub status: engine::Status,
    pub default: bool,
}

#[allow(dead_code)]
fn _keep_imports(_: &launcher::Info, _: &Session) {}
