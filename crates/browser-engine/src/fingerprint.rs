// SPDX-License-Identifier: AGPL-3.0-or-later

use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::cdppipe::Conn;
use crate::netproxy::canonical_zone;

const ORIGIN: &str = "https://fp.anyprofile.invalid/";
const MAX_CHROME_HEIGHT: i32 = 120;
const PROBE_JS: &str = include_str!("../probe.js");

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    #[serde(default)]
    pub canvas: String,
    #[serde(default)]
    pub webgl_vendor: String,
    #[serde(default)]
    pub webgl_renderer: String,
    #[serde(default)]
    pub ua: String,
    #[serde(default)]
    pub platform: String,
    #[serde(default)]
    pub hwc: i32,
    #[serde(default)]
    pub mem: f64,
    #[serde(default)]
    pub screen: String,
    #[serde(default)]
    pub tz: String,
    #[serde(default)]
    pub langs: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default)]
    pub webdriver: bool,
    #[serde(default)]
    pub chrome_h: i32,
    #[serde(default)]
    pub geo: String,
    #[serde(default)]
    pub ice: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub id: String,
    pub ok: bool,
    pub level: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub got: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub want: String,
}

#[derive(Debug, Clone, Default)]
pub struct Expect {
    pub engine: String,
    pub timezone: String,
    pub languages: String,
    pub os: String,
    pub chromium_major: i32,
    pub proxied: bool,
    pub hwc: i32,
    pub primary_lang_only: bool,
    pub geolocation_allowed: bool,
}

fn chrome_major_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"Chrome/(\d+)\.").unwrap())
}

pub async fn capture(conn: &Conn) -> Result<Sample, String> {
    let call_t = Duration::from_secs(15);
    conn.call("", "Browser.getVersion", None, call_t).await?;

    let mut target_id = String::new();
    let mut last_err = String::new();
    for _ in 0..3 {
        match conn
            .call(
                "",
                "Target.createTarget",
                Some(json!({"url": "about:blank", "background": true, "hidden": true})),
                call_t,
            )
            .await
        {
            Ok(v) => {
                if let Some(id) = v.get("targetId").and_then(|s| s.as_str()) {
                    target_id = id.to_string();
                    break;
                }
            }
            Err(e) => {
                last_err = e;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
        }
    }
    if target_id.is_empty() {
        return Err(if last_err.is_empty() {
            "createTarget failed".into()
        } else {
            last_err
        });
    }

    let result = capture_in_target(conn, &target_id, call_t).await;
    let _ = conn
        .call(
            "",
            "Target.closeTarget",
            Some(json!({"targetId": target_id})),
            Duration::from_secs(3),
        )
        .await;
    result
}

async fn capture_in_target(
    conn: &Conn,
    target_id: &str,
    call_t: Duration,
) -> Result<Sample, String> {
    let att = conn
        .call(
            "",
            "Target.attachToTarget",
            Some(json!({"targetId": target_id, "flatten": true})),
            call_t,
        )
        .await?;
    let sid = att
        .get("sessionId")
        .and_then(|s| s.as_str())
        .ok_or("missing sessionId")?
        .to_string();

    conn.call(
        &sid,
        "Fetch.enable",
        Some(json!({"patterns": [{"urlPattern": format!("{ORIGIN}*")}]})),
        call_t,
    )
    .await?;

    let mut rx = conn.subscribe();
    let page_html = BASE64.encode(b"<!doctype html><title>probe</title>");

    conn.call(&sid, "Page.navigate", Some(json!({"url": ORIGIN})), call_t)
        .await?;

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        while let Ok(ev) = rx.try_recv() {
            if ev.method == "Fetch.requestPaused"
                && ev.session_id == sid
                && let Some(req_id) = ev.params.get("requestId").and_then(|s| s.as_str())
            {
                let _ = conn
                    .call(
                        &sid,
                        "Fetch.fulfillRequest",
                        Some(json!({
                            "requestId": req_id,
                            "responseCode": 200,
                            "responseHeaders": [{"name": "Content-Type", "value": "text/html"}],
                            "body": page_html,
                        })),
                        Duration::from_secs(3),
                    )
                    .await;
            }
        }
        if let Ok(r) = conn
            .call(
                &sid,
                "Runtime.evaluate",
                Some(json!({"expression": "location.href + '|' + document.readyState", "returnByValue": true})),
                Duration::from_secs(2),
            )
            .await
            && r.to_string().contains(&format!("{ORIGIN}|complete"))
        {
            break;
        }
        if Instant::now() >= deadline {
            return Err("probe page did not load".into());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let r = conn
        .call(
            &sid,
            "Runtime.evaluate",
            Some(json!({"expression": PROBE_JS, "awaitPromise": true, "returnByValue": true})),
            call_t,
        )
        .await?;
    if let Some(ex) = r.get("exceptionDetails")
        && !ex.is_null()
    {
        return Err(format!("probe threw: {ex}"));
    }
    let val = r
        .get("result")
        .and_then(|o| o.get("value"))
        .cloned()
        .ok_or("probe missing result.value")?;
    let sample: Sample =
        serde_json::from_value(val).map_err(|e| format!("probe result: {e}"))?;
    if !sample.secure {
        return Err("probe page is not a secure context".into());
    }
    Ok(sample)
}

pub fn langs_match(got: &str, want: &str, primary_only: bool) -> bool {
    if !primary_only {
        return got == want;
    }
    primary_lang(got) == primary_lang(want)
}

fn primary_lang(langs: &str) -> String {
    let first = langs.split(',').next().unwrap_or_default().trim();
    first
        .split('-')
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase()
}

fn ua_chromium_major(ua: &str) -> i32 {
    chrome_major_re()
        .captures(ua)
        .and_then(|c| c.get(1))
        .and_then(|m| m.as_str().parse::<i32>().ok())
        .unwrap_or(0)
}

pub fn renewed(baseline: &Sample, got: &Sample) -> bool {
    ua_chromium_major(&baseline.ua) != ua_chromium_major(&got.ua)
}

pub fn compare_or_renew(
    baseline_json: &str,
    got: &Sample,
    want_tz: &str,
    want_langs: &str,
    primary_lang_only: bool,
) -> (String, Vec<String>) {
    if baseline_json.is_empty() {
        return ("baseline".into(), Vec::new());
    }
    let Ok(base) = serde_json::from_str::<Sample>(baseline_json) else {
        return ("baseline".into(), Vec::new());
    };
    if renewed(&base, got) {
        return ("renewed".into(), Vec::new());
    }
    compare(&base, got, want_tz, want_langs, primary_lang_only)
}

pub fn compare(
    baseline: &Sample,
    got: &Sample,
    want_tz: &str,
    want_langs: &str,
    primary_lang_only: bool,
) -> (String, Vec<String>) {
    let mut diff = Vec::new();
    if baseline.canvas != got.canvas {
        diff.push("canvas".into());
    }
    if baseline.webgl_vendor != got.webgl_vendor {
        diff.push("webglVendor".into());
    }
    if baseline.webgl_renderer != got.webgl_renderer {
        diff.push("webglRenderer".into());
    }
    if baseline.ua != got.ua {
        diff.push("ua".into());
    }
    if baseline.platform != got.platform {
        diff.push("platform".into());
    }
    if baseline.hwc != got.hwc {
        diff.push("hwc".into());
    }
    if (baseline.mem - got.mem).abs() > f64::EPSILON {
        diff.push("mem".into());
    }
    if baseline.screen != got.screen {
        diff.push("screen".into());
    }
    if canonical_zone(&got.tz) != canonical_zone(want_tz) {
        diff.push("tz".into());
    }
    if !langs_match(&got.langs, want_langs, primary_lang_only) {
        diff.push("langs".into());
    }
    if diff.is_empty() {
        ("match".into(), diff)
    } else {
        ("drift".into(), diff)
    }
}

pub fn checks(s: &Sample, e: &Expect) -> Vec<Check> {
    let mut out = Vec::new();
    let mut add = |id: &str, level: &str, ok: bool, got: String, want: String| {
        out.push(Check {
            id: id.into(),
            ok,
            level: level.into(),
            got: if ok { String::new() } else { got },
            want: if ok { String::new() } else { want },
        });
    };

    add("webdriver", "danger", !s.webdriver, "true".into(), "false".into());
    if e.proxied {
        let leaked: Vec<&str> = s
            .ice
            .iter()
            .filter(|a| !a.is_empty() && !a.ends_with(".local") && a.parse::<IpAddr>().is_ok())
            .map(String::as_str)
            .collect();
        add(
            "webrtc_ip",
            "danger",
            leaked.is_empty(),
            leaked.join(", "),
            "none".into(),
        );
    }
    add(
        "tz_profile",
        "danger",
        canonical_zone(&s.tz) == canonical_zone(&e.timezone),
        s.tz.clone(),
        e.timezone.clone(),
    );
    add(
        "langs",
        "warn",
        langs_match(&s.langs, &e.languages, e.primary_lang_only),
        s.langs.clone(),
        e.languages.clone(),
    );
    let got_major = chrome_major_re()
        .captures(&s.ua)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .unwrap_or_default();
    let want_major = e.chromium_major.to_string();
    add(
        "ua_version",
        "danger",
        got_major == want_major,
        got_major,
        want_major,
    );
    let want_plat = nav_platform(&e.os).to_string();
    add(
        "platform",
        "danger",
        s.platform == want_plat,
        s.platform.clone(),
        want_plat,
    );
    if s.chrome_h >= 0 {
        add(
            "chrome_height",
            "warn",
            s.chrome_h <= MAX_CHROME_HEIGHT,
            s.chrome_h.to_string(),
            format!("≤ {MAX_CHROME_HEIGHT}"),
        );
    }
    if e.engine == "anybrowser" || e.engine == "apostate" {
        if e.geolocation_allowed {
            add("geolocation", "warn", s.geo == "granted", s.geo.clone(), "granted".into());
        } else {
            add(
                "geolocation",
                "warn",
                s.geo == "denied" || s.geo == "prompt",
                s.geo.clone(),
                "denied".into(),
            );
        }
        if e.hwc > 0 {
            add(
                "hwc_pin",
                "warn",
                s.hwc == e.hwc,
                s.hwc.to_string(),
                e.hwc.to_string(),
            );
        }
    }
    out
}

pub fn nav_platform(os: &str) -> &'static str {
    if os == "windows" { "Win32" } else { "MacIntel" }
}

pub fn major_version(v: &str) -> i32 {
    v.split('.').next().and_then(|p| p.parse().ok()).unwrap_or(0)
}
