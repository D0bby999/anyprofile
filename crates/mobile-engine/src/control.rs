// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mobile UI automation & Portal client over ADB (tap, swipe, type, snapshot, clipboard, notifications).

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::adb::Adb;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UiNode {
    pub ref_id: String,
    pub text: String,
    pub content_desc: String,
    pub resource_id: String,
    pub class_name: String,
    pub clickable: bool,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

impl UiNode {
    pub fn center(&self) -> (i32, i32) {
        ((self.x1 + self.x2) / 2, (self.y1 + self.y2) / 2)
    }
}

pub struct Control<'a> {
    adb: &'a Adb,
}

impl<'a> Control<'a> {
    pub fn new(adb: &'a Adb) -> Self {
        Self { adb }
    }

    pub async fn tap(&self, x: i32, y: i32) -> Result<(), String> {
        self.adb
            .shell(&format!("input tap {x} {y}"), Duration::from_secs(5))
            .await?;
        Ok(())
    }

    pub async fn double_tap(&self, x: i32, y: i32) -> Result<(), String> {
        self.adb
            .shell(
                &format!("input tap {x} {y} && sleep 0.08 && input tap {x} {y}"),
                Duration::from_secs(5),
            )
            .await?;
        Ok(())
    }

    pub async fn long_press(&self, x: i32, y: i32, ms: u32) -> Result<(), String> {
        let d = if ms == 0 { 800 } else { ms };
        self.adb
            .shell(
                &format!("input swipe {x} {y} {x} {y} {d}"),
                Duration::from_secs(10),
            )
            .await?;
        Ok(())
    }

    pub async fn swipe(
        &self,
        x1: i32,
        y1: i32,
        x2: i32,
        y2: i32,
        ms: u32,
    ) -> Result<(), String> {
        let d = if ms == 0 { 300 } else { ms };
        self.adb
            .shell(
                &format!("input swipe {x1} {y1} {x2} {y2} {d}"),
                Duration::from_secs(10),
            )
            .await?;
        Ok(())
    }

    pub async fn type_text(&self, text: &str) -> Result<(), String> {
        let escaped = text
            .replace('\\', "\\\\")
            .replace(' ', "%s")
            .replace('\'', "\\'")
            .replace('"', "\\\"")
            .replace('&', "\\&")
            .replace(';', "\\;");
        self.adb
            .shell(&format!("input text \"{escaped}\""), Duration::from_secs(10))
            .await?;
        Ok(())
    }

    pub async fn press_key(&self, key: &str) -> Result<(), String> {
        let low = key.to_ascii_lowercase();
        let code = match low.as_str() {
            "home" => "KEYCODE_HOME",
            "back" => "KEYCODE_BACK",
            "enter" | "return" => "KEYCODE_ENTER",
            "delete" | "backspace" => "KEYCODE_DEL",
            "recents" | "app_switch" => "KEYCODE_APP_SWITCH",
            "power" => "KEYCODE_POWER",
            "volume_up" => "KEYCODE_VOLUME_UP",
            "volume_down" => "KEYCODE_VOLUME_DOWN",
            _ => key,
        };
        self.adb
            .shell(&format!("input keyevent {code}"), Duration::from_secs(5))
            .await?;
        Ok(())
    }

    pub async fn open_url(&self, url: &str) -> Result<(), String> {
        let safe = url.replace('\'', "'\\''");
        self.adb
            .shell(
                &format!("am start -a android.intent.action.VIEW -d '{safe}'"),
                Duration::from_secs(10),
            )
            .await?;
        Ok(())
    }

    pub async fn current_app(&self) -> Result<Value, String> {
        let out = self
            .adb
            .shell(
                "dumpsys window | grep -E 'mCurrentFocus|mFocusedApp' | head -n 2",
                Duration::from_secs(5),
            )
            .await?;
        Ok(json!({ "raw": out.trim() }))
    }

    pub async fn dump_ui_xml(&self) -> Result<String, String> {
        self.adb
            .shell(
                "uiautomator dump /sdcard/window_dump.xml >/dev/null && cat /sdcard/window_dump.xml",
                Duration::from_secs(15),
            )
            .await
    }

    pub async fn list_packages(&self) -> Result<Vec<String>, String> {
        let out = self
            .adb
            .shell("pm list packages -3", Duration::from_secs(10))
            .await?;
        Ok(out
            .lines()
            .filter_map(|l| l.trim().strip_prefix("package:").map(ToOwned::to_owned))
            .collect())
    }

    pub async fn launch_app(&self, pkg: &str, activity: &str) -> Result<(), String> {
        let cmd = if activity.is_empty() {
            format!("monkey -p {pkg} -c android.intent.category.LAUNCHER 1")
        } else {
            format!("am start -n {pkg}/{activity}")
        };
        self.adb.shell(&cmd, Duration::from_secs(10)).await?;
        Ok(())
    }

    pub async fn stop_app(&self, pkg: &str) -> Result<(), String> {
        self.adb
            .shell(&format!("am force-stop {pkg}"), Duration::from_secs(5))
            .await?;
        Ok(())
    }

    pub async fn clear_app(&self, pkg: &str) -> Result<(), String> {
        self.adb
            .shell(&format!("pm clear {pkg}"), Duration::from_secs(10))
            .await?;
        Ok(())
    }
}
