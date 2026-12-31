// SPDX-License-Identifier: AGPL-3.0-or-later

//! Mobile UI automation & Portal client over ADB (tap, swipe, type, snapshot, launch readiness, stats).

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

/// Maps a user-facing key name to `(KEYCODE_NAME, android_keycode)`.
/// Strict allowlist prevents shell injection through `input keyevent`.
pub fn resolve_key(key: &str) -> Result<(&'static str, i32), String> {
    let low = key.trim().to_ascii_lowercase();
    match low.as_str() {
        "home" | "keycode_home" => Ok(("KEYCODE_HOME", 3)),
        "back" | "keycode_back" => Ok(("KEYCODE_BACK", 4)),
        "enter" | "return" | "keycode_enter" => Ok(("KEYCODE_ENTER", 66)),
        "delete" | "backspace" | "keycode_del" => Ok(("KEYCODE_DEL", 67)),
        "tab" | "keycode_tab" => Ok(("KEYCODE_TAB", 61)),
        "escape" | "esc" | "keycode_escape" => Ok(("KEYCODE_ESCAPE", 111)),
        "recents" | "app_switch" | "keycode_app_switch" => Ok(("KEYCODE_APP_SWITCH", 187)),
        "power" | "keycode_power" => Ok(("KEYCODE_POWER", 26)),
        "volume_up" | "keycode_volume_up" => Ok(("KEYCODE_VOLUME_UP", 24)),
        "volume_down" | "keycode_volume_down" => Ok(("KEYCODE_VOLUME_DOWN", 25)),
        "menu" | "keycode_menu" => Ok(("KEYCODE_MENU", 82)),
        "dpad_up" | "keycode_dpad_up" => Ok(("KEYCODE_DPAD_UP", 19)),
        "dpad_down" | "keycode_dpad_down" => Ok(("KEYCODE_DPAD_DOWN", 20)),
        "dpad_left" | "keycode_dpad_left" => Ok(("KEYCODE_DPAD_LEFT", 21)),
        "dpad_right" | "keycode_dpad_right" => Ok(("KEYCODE_DPAD_RIGHT", 22)),
        "dpad_center" | "keycode_dpad_center" => Ok(("KEYCODE_DPAD_CENTER", 23)),
        "space" | "keycode_space" => Ok(("KEYCODE_SPACE", 62)),
        "paste" | "keycode_paste" => Ok(("KEYCODE_PASTE", 279)),
        _ => Err(format!("unsupported Android key: {key}")),
    }
}

/// Validates and single-quote-escapes ASCII text for `input text '...'`.
fn shell_input_text(text: &str) -> Result<String, String> {
    if text.is_empty() {
        return Err("text must not be empty".into());
    }
    if text.len() > 4096 {
        return Err("text exceeds 4096 bytes".into());
    }
    if text.contains("%s") {
        return Err("ADB input text interprets '%s' as space; use clipboard paste".into());
    }
    let mut encoded = String::with_capacity(text.len() + 8);
    for ch in text.chars() {
        if ch.is_control() {
            return Err("text contains unsupported control characters".into());
        }
        if !ch.is_ascii() {
            return Err("ADB input text supports printable ASCII; use paste for UTF-8".into());
        }
        if ch == ' ' {
            encoded.push_str("%s");
        } else {
            encoded.push(ch);
        }
    }
    Ok(single_quote(&encoded))
}

pub fn single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

fn has_focus(windows: &str, pkg: &str) -> bool {
    let mut saw_focus = false;
    for line in windows.lines() {
        let trimmed = line.trim();
        if trimmed.contains("mScreenOnFully=false") {
            return false;
        }
        if let Some(rest) = trimmed.strip_prefix("mObscuringWindow=")
            && rest != "null"
            && !rest.contains(".ImageWallpaper}")
        {
            return false;
        }
        if trimmed.starts_with("mCurrentFocus=Window{") {
            if trimmed.contains("Splash Screen ") {
                return false;
            }
            if trimmed
                .split_whitespace()
                .any(|part| part.split_once('/').is_some_and(|(owner, _)| owner == pkg))
            {
                saw_focus = true;
            }
        }
    }
    saw_focus
}

fn parse_resolved_component(out: &str, pkg: &str) -> Option<String> {
    for line in out.lines().rev() {
        let t = line.trim();
        if let Some((owner, class)) = t.split_once('/')
            && owner == pkg
            && !class.is_empty()
            && class
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'))
        {
            return Some(format!("{owner}/{class}"));
        }
    }
    None
}

fn validate_pkg(pkg: &str) -> Result<(), String> {
    if pkg.is_empty()
        || pkg.len() > 160
        || !pkg
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_'))
    {
        return Err("invalid Android package".into());
    }
    Ok(())
}

impl<'a> Control<'a> {
    pub fn new(adb: &'a Adb) -> Self {
        Self { adb }
    }

    pub async fn settle_input(&self) {
        let reader_active = self.adb.reader.lock().await.is_connected();
        let ms = if reader_active { 15 } else { 55 };
        tokio::time::sleep(Duration::from_millis(ms)).await;
    }

    pub async fn tap(&self, x: i32, y: i32) -> Result<(), String> {
        if self.adb.reader.lock().await.try_tap(self.adb, x, y).await? {
            return Ok(());
        }
        // 55ms stationary swipe avoids dropped taps under heavy VM load.
        self.adb
            .shell(
                &format!("input swipe {x} {y} {x} {y} 55"),
                Duration::from_secs(5),
            )
            .await?;
        Ok(())
    }

    pub async fn double_tap(&self, x: i32, y: i32) -> Result<(), String> {
        self.tap(x, y).await?;
        tokio::time::sleep(Duration::from_millis(80)).await;
        self.tap(x, y).await
    }

    pub async fn long_press(&self, x: i32, y: i32, ms: u32) -> Result<(), String> {
        let d = if ms == 0 { 800 } else { ms };
        self.swipe(x, y, x, y, d).await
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
        if self
            .adb
            .reader
            .lock()
            .await
            .try_swipe(self.adb, x1, y1, x2, y2, d as i32)
            .await?
        {
            return Ok(());
        }
        self.adb
            .shell(
                &format!("input swipe {x1} {y1} {x2} {y2} {d}"),
                Duration::from_secs(10),
            )
            .await?;
        Ok(())
    }

    pub async fn type_text(&self, text: &str) -> Result<(), String> {
        if text.is_empty() {
            return Err("text must not be empty".into());
        }
        if let Ok(quoted) = shell_input_text(text) {
            self.adb
                .shell(&format!("input text {quoted}"), Duration::from_secs(10))
                .await?;
            return Ok(());
        }
        // UTF-8 / '%s' / multiline fallback via Android clipboard + KEYCODE_PASTE (API 33+).
        if text.len() > 65_536 {
            return Err("text exceeds 65536 bytes".into());
        }
        let quoted = single_quote(text);
        let out = self
            .adb
            .shell(
                &format!("cmd clipboard set text {quoted} 2>&1"),
                Duration::from_secs(10),
            )
            .await?;
        let lower = out.to_ascii_lowercase();
        if lower.contains("no shell command")
            || lower.contains("unknown command")
            || lower.contains("not found")
        {
            return Err(
                "this Android build does not expose adb clipboard paste for UTF-8/multiline text (API 33+ required)"
                    .into(),
            );
        }
        self.adb
            .shell("input keyevent KEYCODE_PASTE", Duration::from_secs(10))
            .await?;
        Ok(())
    }

    pub async fn press_key(&self, key: &str) -> Result<(), String> {
        let (code_name, keycode) = resolve_key(key)?;
        if self
            .adb
            .reader
            .lock()
            .await
            .try_press_key(self.adb, keycode)
            .await?
        {
            return Ok(());
        }
        self.adb
            .shell(&format!("input keyevent {code_name}"), Duration::from_secs(5))
            .await?;
        Ok(())
    }

    pub async fn open_url(&self, url: &str) -> Result<(), String> {
        let safe = single_quote(url);
        self.adb
            .shell(
                &format!("am start -a android.intent.action.VIEW -d {safe}"),
                Duration::from_secs(10),
            )
            .await?;
        Ok(())
    }

    pub async fn current_app(&self) -> Result<Value, String> {
        let out = self
            .adb
            .shell(
                "dumpsys window displays | grep -E 'mCurrentFocus|mFocusedApp|mScreenOnFully|mObscuringWindow' | head -n 8",
                Duration::from_secs(12),
            )
            .await?;
        Ok(json!({ "raw": out.trim() }))
    }

    pub async fn dump_ui_xml(&self) -> Result<String, String> {
        self.adb.reader.lock().await.snapshot(self.adb).await
    }

    pub async fn wait_for_exact_xml(&self, label: &str, timeout_ms: i32) -> Option<Option<String>> {
        self.adb
            .reader
            .lock()
            .await
            .try_wait_for_exact(self.adb, label, timeout_ms)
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

    pub async fn is_foreground(&self, pkg: &str) -> Result<bool, String> {
        let windows = self.current_app().await?;
        Ok(has_focus(windows["raw"].as_str().unwrap_or_default(), pkg))
    }

    pub async fn launch_app(&self, pkg: &str, activity: &str) -> Result<(), String> {
        validate_pkg(pkg)?;
        let component = if !activity.is_empty() {
            let class = activity
                .strip_prefix(pkg)
                .and_then(|s| s.strip_prefix('/'))
                .unwrap_or(activity);
            if class.is_empty()
                || !class
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'$'))
            {
                return Err("invalid Android activity".into());
            }
            Some(format!("{pkg}/{class}"))
        } else {
            let resolved = self
                .adb
                .shell(
                    &format!("cmd package resolve-activity --brief '{pkg}'"),
                    Duration::from_secs(5),
                )
                .await
                .ok();
            resolved
                .as_deref()
                .and_then(|out| parse_resolved_component(out, pkg))
        };

        let (cmd, timeout) = if let Some(comp) = component {
            (
                format!("am start -W -f 0x10200000 -n '{comp}'"),
                Duration::from_secs(45),
            )
        } else {
            (
                format!("monkey -p '{pkg}' -c android.intent.category.LAUNCHER 1"),
                Duration::from_secs(20),
            )
        };
        let output = self.adb.shell(&cmd, timeout).await?;
        if output.lines().any(|line| {
            line.trim_start().starts_with("Error:") || line.contains("No activities found")
        }) {
            return Err(format!("Android rejected launch of {pkg}"));
        }
        self.wait_for_foreground(pkg, Duration::from_secs(45)).await
    }

    pub async fn wait_for_foreground(&self, pkg: &str, budget: Duration) -> Result<(), String> {
        tokio::time::timeout(budget, async {
            let mut focused = false;
            loop {
                let current = self.is_foreground(pkg).await?;
                if current && focused {
                    return Ok(());
                }
                focused = current;
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
        })
        .await
        .map_err(|_| format!("{pkg} did not retain foreground focus"))?
    }

    pub async fn stop_app(&self, pkg: &str) -> Result<(), String> {
        validate_pkg(pkg)?;
        self.adb
            .shell(&format!("am force-stop '{pkg}'"), Duration::from_secs(5))
            .await?;
        Ok(())
    }

    pub async fn clear_app(&self, pkg: &str) -> Result<(), String> {
        validate_pkg(pkg)?;
        self.adb
            .shell(&format!("pm clear '{pkg}'"), Duration::from_secs(10))
            .await?;
        Ok(())
    }

    /// Batched device stats in a single ADB shell call (meminfo, uptime, screen size, battery).
    pub async fn stats(&self) -> Result<Value, String> {
        const CMD: &str = "echo '---SIZE---'; wm size; echo '---UPTIME---'; cat /proc/uptime; echo '---MEM---'; grep -E '^(MemTotal|MemAvailable):' /proc/meminfo; echo '---BAT---'; dumpsys battery | grep -E 'level:|status:'";
        let out = self.adb.shell(CMD, Duration::from_secs(6)).await?;
        let mut size = String::new();
        let mut uptime_s: f64 = 0.0;
        let mut mem_total_kb: u64 = 0;
        let mut mem_avail_kb: u64 = 0;
        let mut battery_pct: Option<i64> = None;
        let mut section = "";
        for line in out.lines() {
            let t = line.trim();
            if t.starts_with("---") && t.ends_with("---") {
                section = t;
                continue;
            }
            match section {
                "---SIZE---" => {
                    if let Some(v) = t.strip_prefix("Override size:").or_else(|| t.strip_prefix("Physical size:")) {
                        size = v.trim().to_string();
                    }
                }
                "---UPTIME---" => {
                    if let Some(first) = t.split_whitespace().next()
                        && let Ok(v) = first.parse::<f64>()
                    {
                        uptime_s = v;
                    }
                }
                "---MEM---" => {
                    let parts: Vec<&str> = t.split_whitespace().collect();
                    if parts.len() >= 2 && let Ok(kb) = parts[1].parse::<u64>() {
                        if parts[0].starts_with("MemTotal") {
                            mem_total_kb = kb;
                        } else if parts[0].starts_with("MemAvailable") {
                            mem_avail_kb = kb;
                        }
                    }
                }
                "---BAT---" => {
                    if let Some(v) = t.strip_prefix("level:")
                        && let Ok(n) = v.trim().parse::<i64>()
                    {
                        battery_pct = Some(n);
                    }
                }
                _ => {}
            }
        }
        Ok(json!({
            "screenSize": size,
            "uptimeSeconds": uptime_s,
            "memTotalMb": mem_total_kb / 1024,
            "memAvailableMb": mem_avail_kb / 1024,
            "batteryLevel": battery_pct,
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn focus_requires_exact_current_window_and_rejects_splash_or_obscured() {
        let windows = "  mScreenOnFully=true\n  mObscuringWindow=Window{123 u0 com.android.systemui/.ImageWallpaper}\n  mCurrentFocus=Window{abcd u0 com.game/.Main}\nmFocusedApp=ActivityRecord{abcd u0 other.game/.Main}";
        assert!(has_focus(windows, "com.game"));
        assert!(!has_focus(windows, "game"));
        assert!(!has_focus(windows, "other.game"));
        assert!(!has_focus("mCurrentFocus=null", "com.game"));

        let splash = "  mCurrentFocus=Window{abcd u0 Splash Screen com.game}";
        assert!(!has_focus(splash, "com.game"));

        let screen_off = "  mScreenOnFully=false\n  mCurrentFocus=Window{abcd u0 com.game/.Main}";
        assert!(!has_focus(screen_off, "com.game"));

        let obscured = "  mObscuringWindow=Window{99 u0 com.android.systemui/Keyguard}\n  mCurrentFocus=Window{abcd u0 com.game/.Main}";
        assert!(!has_focus(obscured, "com.game"));
    }

    #[test]
    fn press_key_blocks_shell_injection() {
        assert_eq!(resolve_key("back").unwrap(), ("KEYCODE_BACK", 4));
        assert_eq!(resolve_key("ENTER").unwrap(), ("KEYCODE_ENTER", 66));
        assert!(resolve_key("4; rm -rf /").is_err());
        assert!(resolve_key("$(id)").is_err());
    }

    #[test]
    fn shell_input_text_single_quotes_and_blocks_unsafe_chars() {
        assert_eq!(shell_input_text("hello world").unwrap(), "'hello%sworld'");
        assert_eq!(shell_input_text("a$b`c'd").unwrap(), "'a$b`c'\\''d'");
        assert_eq!(shell_input_text("100%").unwrap(), "'100%'");
        assert!(shell_input_text("100%s").is_err());
        assert!(shell_input_text("xin chào").is_err());
        assert!(shell_input_text("a\nb").is_err());
    }

    #[test]
    fn parses_resolve_activity_component() {
        let out = "priority=0 preferredOrder=0 match=0x108000\ncom.igg.android.lordsmobile/com.igg.android.lordsmobile.MainActivity\n";
        assert_eq!(
            parse_resolved_component(out, "com.igg.android.lordsmobile").as_deref(),
            Some("com.igg.android.lordsmobile/com.igg.android.lordsmobile.MainActivity")
        );
        assert!(parse_resolved_component("No activity found", "com.x").is_none());
    }
}
