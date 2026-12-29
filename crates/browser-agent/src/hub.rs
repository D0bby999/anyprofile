// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use browser_engine::cdppipe;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;

use crate::imgmark::{self, MarkBox};

pub const MAX_TEXT: usize = 40_000;
const CALL_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TabInfo {
    pub id: String,
    pub title: String,
    pub url: String,
    pub current: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub dialog: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkEntry {
    pub request_id: String,
    pub method: String,
    pub url: String,
    pub status: i64,
    pub resource_type: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConsoleEntry {
    pub level: String,
    pub text: String,
}

struct TabState {
    target_id: String,
    session_id: String,
    last_snapshot: String,
    dialog: String,
    network: Vec<NetworkEntry>,
    console: Vec<ConsoleEntry>,
}

pub struct Browser {
    pub profile_id: String,
    conn: Arc<cdppipe::Conn>,
    state: Mutex<BrowserState>,
    fg_lock: AsyncMutex<()>,
}

struct BrowserState {
    tabs: HashMap<String, TabState>,
    current: String,
    last_use: Instant,
    active: bool,
}

pub struct Hub {
    idle: Duration,
    browsers: Mutex<HashMap<String, Arc<Browser>>>,
}

impl Hub {
    pub fn new(idle: Duration) -> Self {
        Self {
            idle,
            browsers: Mutex::new(HashMap::new()),
        }
    }

    pub fn for_profile(&self, profile_id: &str, conn: Arc<cdppipe::Conn>) -> Arc<Browser> {
        let mut map = self.browsers.lock().unwrap();
        if let Some(existing) = map.get(profile_id)
            && Arc::ptr_eq(&existing.conn, &conn)
        {
            return Arc::clone(existing);
        }
        let b = Arc::new(Browser {
            profile_id: profile_id.to_string(),
            conn: Arc::clone(&conn),
            state: Mutex::new(BrowserState {
                tabs: HashMap::new(),
                current: String::new(),
                last_use: Instant::now(),
                active: false,
            }),
            fg_lock: AsyncMutex::new(()),
        });
        let weak = Arc::downgrade(&b);
        let mut rx = conn.subscribe();
        tokio::spawn(async move {
            while let Ok(ev) = rx.recv().await {
                let Some(browser) = weak.upgrade() else { break };
                browser.handle_event(&ev);
            }
        });
        map.insert(profile_id.to_string(), Arc::clone(&b));
        b
    }

    pub fn active(&self) -> Vec<String> {
        let map = self.browsers.lock().unwrap();
        let mut out = Vec::new();
        for (id, b) in map.iter() {
            let mut st = b.state.lock().unwrap();
            if st.active && st.last_use.elapsed() > self.idle {
                st.active = false;
            }
            if st.active {
                out.push(id.clone());
            }
        }
        out.sort();
        out
    }
}

impl Browser {
    fn touch(&self) {
        let mut st = self.state.lock().unwrap();
        st.last_use = Instant::now();
        st.active = true;
    }

    fn handle_event(&self, ev: &cdppipe::Event) {
        let mut st = self.state.lock().unwrap();
        let Some(tab) = st.tabs.values_mut().find(|t| t.session_id == ev.session_id) else {
            return;
        };
        match ev.method.as_str() {
            "Page.javascriptDialogOpening" => {
                let msg = ev
                    .params
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                tab.dialog = msg;
                let conn = Arc::clone(&self.conn);
                let sid = tab.session_id.clone();
                tokio::spawn(async move {
                    let _ = conn
                        .call(
                            &sid,
                            "Page.handleJavaScriptDialog",
                            Some(json!({"accept": true})),
                            Duration::from_secs(3),
                        )
                        .await;
                });
            }
            "Network.responseReceived" => {
                let req_id = ev
                    .params
                    .get("requestId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let rtype = ev
                    .params
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let resp = ev.params.get("response");
                let url = resp
                    .and_then(|r| r.get("url"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let status = resp
                    .and_then(|r| r.get("status"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0);
                if tab.network.len() >= 500 {
                    tab.network.remove(0);
                }
                tab.network.push(NetworkEntry {
                    request_id: req_id,
                    method: String::new(),
                    url,
                    status,
                    resource_type: rtype,
                });
            }
            "Runtime.consoleAPICalled" => {
                let level = ev
                    .params
                    .get("type")
                    .and_then(Value::as_str)
                    .unwrap_or("log")
                    .to_string();
                let text = ev
                    .params
                    .get("args")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|a| {
                                a.get("value")
                                    .and_then(Value::as_str)
                                    .or_else(|| a.get("description").and_then(Value::as_str))
                            })
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                    .unwrap_or_default();
                if tab.console.len() >= 200 {
                    tab.console.remove(0);
                }
                tab.console.push(ConsoleEntry { level, text });
            }
            _ => {}
        }
    }

    pub async fn list_tabs(&self) -> Result<Vec<TabInfo>, String> {
        self.touch();
        let res = self
            .conn
            .call("", "Target.getTargets", None, CALL_TIMEOUT)
            .await?;
        let cur = self.state.lock().unwrap().current.clone();
        let mut out = Vec::new();
        if let Some(arr) = res.get("targetInfos").and_then(Value::as_array) {
            for t in arr {
                if t.get("type").and_then(Value::as_str) != Some("page") {
                    continue;
                }
                let id = t
                    .get("targetId")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                out.push(TabInfo {
                    current: id == cur,
                    id,
                    title: t
                        .get("title")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    url: t
                        .get("url")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .to_string(),
                    dialog: String::new(),
                });
            }
        }
        Ok(out)
    }

    pub async fn open_tab(&self, url: &str) -> Result<String, String> {
        self.touch();
        let target_url = if url.is_empty() { "about:blank" } else { url };
        let res = self
            .conn
            .call(
                "",
                "Target.createTarget",
                Some(json!({"url": target_url})),
                CALL_TIMEOUT,
            )
            .await?;
        let tid = res
            .get("targetId")
            .and_then(Value::as_str)
            .ok_or("createTarget missing targetId")?
            .to_string();
        let _ = self.ensure_session(&tid).await?;
        self.state.lock().unwrap().current = tid.clone();
        Ok(tid)
    }

    pub async fn close_tab(&self, tab_id: &str) -> Result<(), String> {
        self.touch();
        let tid = self.resolve_tab_id(tab_id).await?;
        let _ = self
            .conn
            .call(
                "",
                "Target.closeTarget",
                Some(json!({"targetId": tid})),
                CALL_TIMEOUT,
            )
            .await?;
        let mut st = self.state.lock().unwrap();
        st.tabs.remove(&tid);
        if st.current == tid {
            st.current.clear();
        }
        Ok(())
    }

    pub async fn navigate(&self, tab_id: &str, url: &str) -> Result<String, String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        self.conn
            .call(&sid, "Page.navigate", Some(json!({"url": url})), CALL_TIMEOUT)
            .await?;
        Ok(url.to_string())
    }

    pub async fn snapshot(
        &self,
        tab_id: &str,
        mode: &str,
    ) -> Result<String, String> {
        self.touch();
        let tid = self.resolve_tab_id(tab_id).await?;
        let sid = self.ensure_session(&tid).await?;
        let prev = self
            .state
            .lock()
            .unwrap()
            .tabs
            .get(&tid)
            .map(|t| t.last_snapshot.clone())
            .unwrap_or_default();

        let ax = self
            .conn
            .call(&sid, "Accessibility.getFullAXTree", Some(json!({})), CALL_TIMEOUT)
            .await?;
        let body = format_ax_tree(&ax, mode == "interactive", MAX_TEXT);

        let info = self.describe_tab(&tid, &sid).await;
        if let Some(t) = self.state.lock().unwrap().tabs.get_mut(&tid) {
            t.last_snapshot = body.clone();
        }
        let mut head = format!("Tab {}: {}\nURL: {}\n", info.id, info.title, info.url);
        if !info.dialog.is_empty() {
            head.push_str(&format!("Dialog: {}\n", info.dialog));
        }

        if mode == "diff" {
            let (diff, _is_diff) = imgmark::snapshot_diff(&prev, &body);
            return Ok(format!("{head}\n{diff}"));
        }
        Ok(format!("{head}\n{body}"))
    }

    pub async fn click_at(&self, tab_id: &str, x: f64, y: f64) -> Result<(), String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        for (ty, clicks) in [("mouseMoved", 0), ("mousePressed", 1), ("mouseReleased", 1)] {
            self.conn
                .call(
                    &sid,
                    "Input.dispatchMouseEvent",
                    Some(json!({
                        "type": ty,
                        "x": x,
                        "y": y,
                        "button": "left",
                        "clickCount": clicks,
                    })),
                    CALL_TIMEOUT,
                )
                .await?;
        }
        Ok(())
    }

    pub async fn type_text(&self, tab_id: &str, text: &str) -> Result<(), String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        self.conn
            .call(&sid, "Input.insertText", Some(json!({"text": text})), CALL_TIMEOUT)
            .await?;
        Ok(())
    }

    pub async fn press_key(&self, tab_id: &str, key: &str) -> Result<(), String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        for ty in ["keyDown", "keyUp"] {
            self.conn
                .call(
                    &sid,
                    "Input.dispatchKeyEvent",
                    Some(json!({"type": ty, "key": key})),
                    CALL_TIMEOUT,
                )
                .await?;
        }
        Ok(())
    }

    pub async fn eval_string(&self, tab_id: &str, expr: &str) -> Result<String, String> {
        self.touch();
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let r = self
            .conn
            .call(
                &sid,
                "Runtime.evaluate",
                Some(json!({"expression": expr, "returnByValue": true, "awaitPromise": true})),
                CALL_TIMEOUT,
            )
            .await?;
        let val = r.get("result").and_then(|o| o.get("value"));
        Ok(match val {
            Some(Value::String(s)) => s.clone(),
            Some(v) => v.to_string(),
            None => String::new(),
        })
    }

    pub async fn screenshot(&self, tab_id: &str, boxes: &[MarkBox]) -> Result<Vec<u8>, String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let r = self
            .conn
            .call(
                &sid,
                "Page.captureScreenshot",
                Some(json!({"format": "jpeg", "quality": 75})),
                CALL_TIMEOUT,
            )
            .await?;
        let b64 = r
            .get("data")
            .and_then(Value::as_str)
            .ok_or("screenshot missing data")?;
        let raw = BASE64.decode(b64).map_err(|e| e.to_string())?;
        if boxes.is_empty() {
            Ok(raw)
        } else {
            imgmark::annotate_jpeg(&raw, boxes, 75)
        }
    }

    pub fn network_requests(&self, tab_id: &str) -> Vec<NetworkEntry> {
        let st = self.state.lock().unwrap();
        let tid = if tab_id.is_empty() { &st.current } else { tab_id };
        st.tabs.get(tid).map(|t| t.network.clone()).unwrap_or_default()
    }

    pub fn console_errors(&self, tab_id: &str) -> Vec<ConsoleEntry> {
        let st = self.state.lock().unwrap();
        let tid = if tab_id.is_empty() { &st.current } else { tab_id };
        st.tabs.get(tid).map(|t| t.console.clone()).unwrap_or_default()
    }

    async fn resolve_tab_id(&self, tab_id: &str) -> Result<String, String> {
        if !tab_id.is_empty() {
            return Ok(tab_id.to_string());
        }
        let cur = self.state.lock().unwrap().current.clone();
        if !cur.is_empty() {
            return Ok(cur);
        }
        let tabs = self.list_tabs().await?;
        if let Some(first) = tabs.first() {
            self.state.lock().unwrap().current = first.id.clone();
            return Ok(first.id.clone());
        }
        self.open_tab("about:blank").await
    }

    async fn ensure_session(&self, target_id: &str) -> Result<String, String> {
        if let Some(sid) = self
            .state
            .lock()
            .unwrap()
            .tabs
            .get(target_id)
            .map(|t| t.session_id.clone())
        {
            return Ok(sid);
        }
        let att = self
            .conn
            .call(
                "",
                "Target.attachToTarget",
                Some(json!({"targetId": target_id, "flatten": true})),
                CALL_TIMEOUT,
            )
            .await?;
        let sid = att
            .get("sessionId")
            .and_then(Value::as_str)
            .ok_or("attachToTarget missing sessionId")?
            .to_string();
        for domain in ["Page.enable", "Runtime.enable", "Network.enable", "Accessibility.enable"] {
            let _ = self.conn.call(&sid, domain, None, Duration::from_secs(5)).await;
        }
        self.state.lock().unwrap().tabs.insert(
            target_id.to_string(),
            TabState {
                target_id: target_id.to_string(),
                session_id: sid.clone(),
                last_snapshot: String::new(),
                dialog: String::new(),
                network: Vec::new(),
                console: Vec::new(),
            },
        );
        Ok(sid)
    }

    async fn describe_tab(&self, target_id: &str, sid: &str) -> TabInfo {
        let eval = self
            .conn
            .call(
                sid,
                "Runtime.evaluate",
                Some(json!({"expression": "JSON.stringify({title: document.title, url: location.href})", "returnByValue": true})),
                Duration::from_secs(3),
            )
            .await
            .ok();
        let (mut title, mut url) = (String::new(), String::new());
        if let Some(raw) = eval
            .as_ref()
            .and_then(|v| v.get("result"))
            .and_then(|r| r.get("value"))
            .and_then(Value::as_str)
            && let Ok(parsed) = serde_json::from_str::<Value>(raw)
        {
            title = parsed
                .get("title")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            url = parsed
                .get("url")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
        }
        let dialog = self
            .state
            .lock()
            .unwrap()
            .tabs
            .get(target_id)
            .map(|t| t.dialog.clone())
            .unwrap_or_default();
        TabInfo {
            id: target_id.to_string(),
            title,
            url,
            current: true,
            dialog,
        }
    }
}

pub fn format_ax_tree(ax: &Value, interactive_only: bool, max_chars: usize) -> String {
    let actionable: HashSet<&str> = [
        "button", "link", "textbox", "searchbox", "combobox", "checkbox", "radio", "switch",
        "menuitem", "menuitemcheckbox", "menuitemradio", "tab", "option", "slider", "spinbutton",
        "listbox", "treeitem",
    ]
    .into_iter()
    .collect();

    let Some(nodes) = ax.get("nodes").and_then(Value::as_array) else {
        return String::new();
    };
    let mut out = String::new();
    for n in nodes {
        if n.get("ignored").and_then(Value::as_bool).unwrap_or(false) {
            continue;
        }
        let role = n
            .get("role")
            .and_then(|r| r.get("value"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        if role.is_empty() || matches!(role, "generic" | "none" | "presentation" | "InlineTextBox") {
            continue;
        }
        let is_act = actionable.contains(role);
        if interactive_only && !is_act {
            continue;
        }
        let name = n
            .get("name")
            .and_then(|r| r.get("value"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        let val = n
            .get("value")
            .and_then(|r| r.get("value"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim();
        if name.is_empty() && val.is_empty() && !is_act {
            continue;
        }
        let dom_id = n.get("backendDOMNodeId").and_then(Value::as_i64).unwrap_or(0);
        let line = if dom_id > 0 && is_act {
            format!("[e{dom_id}] {role} {:?}{}\n", name, if val.is_empty() { String::new() } else { format!(" = {val:?}") })
        } else {
            format!("{role} {:?}\n", name)
        };
        if out.len() + line.len() > max_chars {
            out.push_str("... (truncated)\n");
            break;
        }
        out.push_str(&line);
    }
    out
}

#[allow(dead_code)]
fn _keep_tab_target_id(t: &TabState) -> &str {
    &t.target_id
}
