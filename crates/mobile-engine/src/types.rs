// SPDX-License-Identifier: AGPL-3.0-or-later

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const APK_HOST_NOTES: &str = "__anyprofile_apk_runner__";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Device {
    pub id: String,
    pub name: String,
    pub driver: String,
    pub platform: String,
    pub driver_ref: String,
    pub proxy_id: String,
    pub ram_mb: i32,
    pub cpus: i32,
    pub preset: String,
    pub screen_w: i32,
    pub screen_h: i32,
    pub density: i32,
    pub with_gms: bool,
    pub identity_json: String,
    pub apk_package: String,
    #[serde(default)]
    pub is_apk_host: bool,
    pub image_version: String,
    pub android_id: String,
    pub orientation: String,
}

impl Device {
    pub fn is_apk(&self) -> bool {
        !self.apk_package.is_empty() || self.is_apk_host
    }
}

impl From<&storage_core::store::MobileDevice> for Device {
    fn from(d: &storage_core::store::MobileDevice) -> Self {
        Self {
            id: d.id.clone(),
            name: d.name.clone(),
            driver: d.driver.clone(),
            platform: d.platform.clone(),
            driver_ref: d.driver_ref.clone(),
            proxy_id: d.proxy_id.clone(),
            ram_mb: d.ram_mb,
            cpus: d.cpus,
            preset: d.preset.clone(),
            screen_w: d.screen_w,
            screen_h: d.screen_h,
            density: d.density,
            with_gms: d.with_gms,
            identity_json: d.identity_json.clone(),
            apk_package: d.apk_package.clone(),
            is_apk_host: d.notes == APK_HOST_NOTES,
            image_version: d.image_version.clone(),
            android_id: String::new(),
            orientation: String::new(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobileRun {
    pub device_id: String,
    pub pid: i32,
    pub pid_start_time: String,
    pub adb_port: u16,
    pub relay_port: u16,
    pub state: String,
    pub phase: String,
    pub error: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewBadge {
    pub country: String,
    pub status: String,
    pub label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewInputEvent {
    pub kind: String,
    pub phase: String,
    pub rx: f64,
    pub ry: f64,
    pub dy: f64,
    pub code: i32,
    pub down: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceIdentity {
    #[serde(default)]
    pub template: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub brand: String,
    #[serde(default)]
    pub manufacturer: String,
    #[serde(default)]
    pub device: String,
    #[serde(default)]
    pub product: String,
    #[serde(default)]
    pub board: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub hardware: String,
    #[serde(default)]
    pub fingerprint: String,
    #[serde(default)]
    pub build_id: String,
    #[serde(default)]
    pub incremental: String,
    #[serde(default)]
    pub serial: String,
    #[serde(default)]
    pub android_id: String,
}

pub fn parse_identity(raw: &str) -> Option<DeviceIdentity> {
    if raw.trim().is_empty() {
        return None;
    }
    serde_json::from_str(raw).ok()
}

pub fn valid_prop_value(v: &str) -> bool {
    !v.is_empty() && !v.contains(['\n', '\r', '\0']) && v.len() < 92
}

pub fn mac_for(device_id: &str) -> String {
    let h = Sha256::digest(device_id.as_bytes());
    // Locally administered unicast MAC matching internal/mobile/vm.MACFor.
    format!(
        "52:54:00:{:02x}:{:02x}:{:02x}",
        h[0], h[1], h[2]
    )
}

pub fn screen_of(d: &Device) -> (i32, i32, i32) {
    let w = if d.screen_w > 0 { d.screen_w } else { 780 };
    let h = if d.screen_h > 0 { d.screen_h } else { 1688 };
    let dpi = if d.density > 0 { d.density } else { 320 };
    (w, h, dpi)
}
