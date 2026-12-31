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
pub struct ExitSummary {
    pub ip: String,
    pub country: String,
    pub at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Flag {
    pub id: String,
    pub level: String,
    #[serde(default)]
    pub params: HashMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfileRow {
    #[serde(flatten)]
    pub profile: Profile,
    pub state: String,
    #[serde(default)]
    pub mode: String,
    #[serde(default)]
    pub state_error: String,
    pub cdp_port: u16,
    #[serde(default)]
    pub proxy_label: String,
    #[serde(default)]
    pub proxy_country: String,
    #[serde(default)]
    pub proxy_exit_ip: String,
    #[serde(default)]
    pub proxy_expiry: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit: Option<ExitSummary>,
    #[serde(default)]
    pub flags: Vec<Flag>,
    #[serde(default)]
    pub checks: Vec<fingerprint::Check>,
    #[serde(default)]
    pub position: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProfilePage {
    pub rows: Vec<ProfileRow>,
    pub total: i64,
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
    pub engine: String,
    #[serde(default)]
    pub base_name: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub proxy: String,
    #[serde(default)]
    pub sites: Vec<String>,
    #[serde(default)]
    pub start_url: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateInput {
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub source_id: String,
    #[serde(default)]
    pub base_name: String,
    #[serde(default)]
    pub count: usize,
    #[serde(default)]
    pub proxy: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyRow {
    #[serde(flatten)]
    pub proxy: Proxy,
    #[serde(default)]
    pub used_by: Vec<String>,
    #[serde(default)]
    pub expiry: String,
    #[serde(default)]
    pub assignable: bool,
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
    pub note: String,
    #[serde(default)]
    pub expires_on: String,
    #[serde(default)]
    pub scheme: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub port: Option<i32>,
    #[serde(default)]
    pub username: Option<String>,
    #[serde(default)]
    pub password: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddProxyResult {
    pub proxy: ProxyRow,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub check_err: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportResult {
    pub added: usize,
    #[serde(default)]
    pub failed: Vec<netproxy::ParsedLine>,
    #[serde(default)]
    pub unreachable: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rejected: Vec<String>,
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
pub struct FolderList {
    pub folders: Vec<FolderRow>,
    pub unfiled: i32,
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
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub site: String,
    #[serde(default)]
    pub proxy: String,
    #[serde(default)]
    pub on_open: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiSettings {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub agent_manage: bool,
    #[serde(default)]
    pub agent_mute_audio: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiStatus {
    pub enabled: bool,
    pub port: u16,
    pub agent_manage: bool,
    pub agent_mute_audio: bool,
    pub running: bool,
    #[serde(default)]
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SnapshotSettings {
    #[serde(default)]
    pub auto: bool,
    #[serde(default)]
    pub keep: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Orphan {
    pub id: String,
    pub bytes: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageInfo {
    pub profiles_bytes: i64,
    pub snapshots_bytes: i64,
    pub mobile_bytes: i64,
    pub mobile_runtime_bytes: i64,
    pub engines_bytes: i64,
    pub apk_cache_bytes: i64,
    pub uploads_bytes: i64,
    pub logs_bytes: i64,
    pub total_bytes: i64,
    #[serde(default)]
    pub orphans: Vec<Orphan>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub current: String,
    #[serde(default)]
    pub latest: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub notes: String,
    pub available: bool,
    #[serde(default)]
    pub checked_at: String,
    pub auto: bool,
    pub ready: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WhatsNew {
    #[serde(default)]
    pub version: String,
    #[serde(default)]
    pub notes: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineRelease {
    pub engine: String,
    pub version: String,
    pub chromium: String,
    pub installed: bool,
    #[serde(default)]
    pub problem: String,
    #[serde(default)]
    pub date: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub profiles: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayProtectInfo {
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub gsf_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issued_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked_at: Option<i64>,
    #[serde(default)]
    pub registration_url: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileRow {
    #[serde(flatten)]
    pub device: MobileDevice,
    pub state: String,
    #[serde(default)]
    pub error: String,
    #[serde(default, skip_serializing_if = "is_zero_u16")]
    pub adb_port: u16,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub landscape: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub afk_background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_protect: Option<PlayProtectInfo>,
}

fn is_zero_u16(v: &u16) -> bool {
    *v == 0
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileInput {
    #[serde(default)]
    pub name: String,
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
    pub with_gms: Option<bool>,
    #[serde(default)]
    pub identity_template: Option<String>,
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
    #[serde(default)]
    pub warning: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Component {
    #[serde(default)]
    pub engine: String,
    #[serde(default)]
    pub installed: String,
    #[serde(default)]
    pub latest: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallStatus {
    pub runtime: Component,
    pub image: Component,
    pub can_update: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileEngineChoice {
    pub driver: String,
    pub kind: String,
    pub default: bool,
    pub ready: bool,
    pub device_count: usize,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<InstallStatus>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileAvailability {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<InstallStatus>,
    #[serde(default)]
    pub engines: Vec<InstallStatus>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<MobileEngineChoice>,
    pub supported: bool,
    pub driver: String,
    pub pro: bool,
    pub ready: bool,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub message: String,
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
    pub failed: usize,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub errors: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactDiskResult {
    pub before_mb: i64,
    pub after_mb: i64,
    pub freed_mb: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkInput {
    pub file_path: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub identity_template: String,
    #[serde(default)]
    pub create_shortcut: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkImportInput {
    pub package: String,
    #[serde(default)]
    pub device_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub identity_template: String,
    #[serde(default)]
    pub create_shortcut: bool,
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
    pub identity_template: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkInspect {
    pub file_path: String,
    pub size_bytes: i64,
    pub package: String,
    pub label: String,
    pub version_name: String,
    pub version_code: i64,
    pub min_sdk: i32,
    pub target_sdk: i32,
    pub launch_activity: String,
    pub orientation: String,
    #[serde(default)]
    pub abis: Vec<String>,
    pub is_split_bundle: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon_data: String,
    pub abi_compatible: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub abi_warning: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkStoreApp {
    pub package: String,
    pub title: String,
    pub developer: String,
    pub icon_url: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub rating: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub category: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkStoreInstallInput {
    pub package: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub orientation: String,
    #[serde(default)]
    pub identity_template: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub create_shortcut: bool,
    #[serde(default)]
    pub launch_after: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkStoreRequest {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub proxy_id: String,
    #[serde(default)]
    pub device_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkUpdateCheck {
    pub package: String,
    pub current_version: String,
    pub current_code: i64,
    pub latest_version: String,
    pub latest_code: i64,
    pub update_available: bool,
    pub source: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_device_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UncatalogedApk {
    pub package: String,
    pub device_id: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkHostConfig {
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub ram_mb: i32,
    #[serde(default)]
    pub cpus: i32,
    #[serde(default)]
    pub with_gms: bool,
    #[serde(default)]
    pub keep_running: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkHostInfo {
    pub host_id: String,
    pub state: String,
    pub disk_mb: i64,
    pub profile: String,
    pub ram_mb: i32,
    pub cpus: i32,
    pub with_gms: bool,
    pub keep_running: bool,
    #[serde(default)]
    pub active_package: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ApkAccountRow {
    #[serde(flatten)]
    pub row: MobileRow,
    pub package: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Jitter {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub delay_min_ms: i64,
    #[serde(default)]
    pub delay_max_ms: i64,
    #[serde(default)]
    pub offset_px: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncStatus {
    pub active: bool,
    #[serde(default)]
    pub master_id: String,
    #[serde(default)]
    pub followers: Vec<String>,
    pub jitter: Jitter,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayOptions {
    #[serde(default)]
    pub loops: i32,
    #[serde(default)]
    pub speed: f64,
    #[serde(default)]
    pub parallelism: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroStep {
    pub kind: String,
    #[serde(default)]
    pub delay_ms: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rx: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ry: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rx2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ry2: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selector: Option<mobile_engine::snapshot::TargetSelector>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BatchInstallItem {
    pub device_id: String,
    pub device_name: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroScript {
    pub id: String,
    pub name: String,
    pub created_at: String,
    #[serde(default)]
    pub steps: Vec<MacroStep>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaToolStatus {
    pub installed: bool,
    pub managed: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub path: String,
    pub ffmpeg: bool,
    pub default_dir: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaDownloadRequest {
    pub url: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub out_dir: String,
    #[serde(default)]
    pub format: String,
    #[serde(default)]
    pub playlist: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaDownloadResult {
    pub files: Vec<String>,
    pub out_dir: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub extractor: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub used_profile: String,
    pub used_cookies: bool,
    pub used_proxy: bool,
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
pub struct DeviceInfo {
    pub install_id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub last_seen: i64,
    #[serde(default)]
    pub current: bool,
}

pub type AccountDevice = DeviceInfo;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AccountLicense {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub features: Vec<String>,
    #[serde(default)]
    pub max_devices: i32,
    #[serde(default)]
    pub paid_through: i64,
    #[serde(default)]
    pub license_expires_at: i64,
    #[serde(default)]
    pub grace_until: i64,
    #[serde(default)]
    pub updates_through: i64,
    #[serde(default)]
    pub devices: i32,
    #[serde(default)]
    pub email: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProAccountStatus {
    pub signed_in: bool,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub license: Option<AccountLicense>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TotpCode {
    pub code: String,
    pub seconds_left: i32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupResult {
    pub profiles: usize,
    pub proxies: usize,
    pub accounts: usize,
    pub extensions: usize,
    pub bytes: u64,
    pub profiles_here: usize,
    pub proxies_here: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CookieImport {
    pub imported: usize,
    pub skipped: usize,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub site_mismatch: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineInfo {
    #[serde(flatten)]
    pub status: engine::Status,
    pub default: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Persona {
    pub id: String,
    pub screen: String,
    pub gpu: String,
    pub weight: f64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackInput {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub rating: u8,
    #[serde(default)]
    pub message: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub include_diagnostics: bool,
    #[serde(default)]
    pub page: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeedbackReceipt {
    pub id: String,
}

#[allow(dead_code)]
fn _keep_imports(_: &launcher::Info, _: &Session) {}
