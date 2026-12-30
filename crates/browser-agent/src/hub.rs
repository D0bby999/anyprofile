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
const FILE_CHOOSER_TIMEOUT: Duration = Duration::from_secs(10);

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

pub type ActiveCallback = Arc<dyn Fn() + Send + Sync>;

pub struct Browser {
    pub profile_id: String,
    conn: Arc<cdppipe::Conn>,
    state: Arc<Mutex<BrowserState>>,
    idle: Duration,
    on_active_change: ActiveCallback,
    fg_lock: AsyncMutex<()>,
    attach_lock: AsyncMutex<()>,
}

struct BrowserState {
    tabs: HashMap<String, TabState>,
    current: String,
    last_use: Instant,
    active: bool,
}

pub struct Hub {
    idle: Duration,
    browsers: Arc<Mutex<HashMap<String, Arc<Browser>>>>,
    on_active_change: ActiveCallback,
}

impl Hub {
    pub fn new(idle: Duration) -> Self {
        Self::with_on_change(idle, Arc::new(|| {}))
    }

    pub fn with_on_change(idle: Duration, on_active_change: ActiveCallback) -> Self {
        Self {
            idle,
            browsers: Arc::new(Mutex::new(HashMap::new())),
            on_active_change,
        }
    }

    pub fn for_profile(&self, profile_id: &str, conn: Arc<cdppipe::Conn>) -> Arc<Browser> {
        let mut map = self.browsers.lock().unwrap();
        if let Some(existing) = map.get(profile_id)
            && Arc::ptr_eq(&existing.conn, &conn)
            && !conn.is_closed()
        {
            return Arc::clone(existing);
        }
        let b = Arc::new(Browser {
            profile_id: profile_id.to_string(),
            conn: Arc::clone(&conn),
            state: Arc::new(Mutex::new(BrowserState {
                tabs: HashMap::new(),
                current: String::new(),
                last_use: Instant::now(),
                active: false,
            })),
            idle: self.idle,
            on_active_change: Arc::clone(&self.on_active_change),
            fg_lock: AsyncMutex::new(()),
            attach_lock: AsyncMutex::new(()),
        });
        let weak = Arc::downgrade(&b);
        let conn_watch = Arc::clone(&conn);
        let browsers_map = Arc::clone(&self.browsers);
        let pid = profile_id.to_string();
        let mut rx = conn.subscribe();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = conn_watch.wait_closed() => break,
                    res = rx.recv() => match res {
                        Ok(ev) => {
                            let Some(browser) = weak.upgrade() else { break };
                            browser.handle_event(&ev);
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {
                            if let Some(browser) = weak.upgrade() {
                                tokio::spawn(async move { browser.prune_dead_tabs().await });
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            }
            if let Some(browser) = weak.upgrade() {
                browser.deactivate();
                let mut map = browsers_map.lock().unwrap();
                if map.get(&pid).is_some_and(|cur| Arc::ptr_eq(cur, &browser)) {
                    map.remove(&pid);
                }
            }
        });
        let replaced = map.insert(profile_id.to_string(), Arc::clone(&b));
        drop(map);
        if let Some(old) = replaced {
            old.deactivate();
        }
        b
    }

    pub fn active(&self) -> Vec<String> {
        let mut changed = false;
        let out = {
            let map = self.browsers.lock().unwrap();
            let mut out = Vec::new();
            for (id, b) in map.iter() {
                let mut st = b.state.lock().unwrap();
                if st.active && (b.conn.is_closed() || st.last_use.elapsed() > self.idle) {
                    st.active = false;
                    changed = true;
                }
                if st.active {
                    out.push(id.clone());
                }
            }
            out.sort();
            out
        };
        if changed {
            (self.on_active_change)();
        }
        out
    }
}

impl Browser {
    fn touch(&self) {
        if self.conn.is_closed() {
            return;
        }
        let became_active = {
            let mut st = self.state.lock().unwrap();
            st.last_use = Instant::now();
            let was = st.active;
            st.active = true;
            !was
        };
        if became_active {
            (self.on_active_change)();
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let state = Arc::clone(&self.state);
                let idle = self.idle;
                let cb = Arc::clone(&self.on_active_change);
                handle.spawn(async move {
                    loop {
                        let remaining = {
                            let mut st = state.lock().unwrap();
                            if !st.active {
                                return;
                            }
                            let elapsed = st.last_use.elapsed();
                            if elapsed >= idle {
                                st.active = false;
                                None
                            } else {
                                Some(idle - elapsed)
                            }
                        };
                        match remaining {
                            Some(wait) => tokio::time::sleep(wait).await,
                            None => {
                                (cb)();
                                return;
                            }
                        }
                    }
                });
            }
        }
    }

    fn deactivate(&self) {
        let was_active = {
            let mut st = self.state.lock().unwrap();
            let was = st.active;
            st.active = false;
            was
        };
        if was_active {
            (self.on_active_change)();
        }
    }

    fn handle_event(&self, ev: &cdppipe::Event) {
        let mut st = self.state.lock().unwrap();
        if ev.method == "Target.detachedFromTarget" {
            let sid = ev
                .params
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let tid = ev
                .params
                .get("targetId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let cur = st.current.clone();
            let mut removed_current = false;
            st.tabs.retain(|k, t| {
                let drop =
                    (!sid.is_empty() && t.session_id == sid) || (!tid.is_empty() && k == tid);
                if drop && cur == *k {
                    removed_current = true;
                }
                !drop
            });
            if removed_current || (!tid.is_empty() && st.current == tid) {
                st.current.clear();
            }
            return;
        }
        if ev.method == "Target.targetDestroyed" {
            let tid = ev
                .params
                .get("targetId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !tid.is_empty() {
                st.tabs.remove(tid);
                if st.current == tid {
                    st.current.clear();
                }
            }
            return;
        }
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
        self.dispatch_key(&sid, key).await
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

    pub async fn click_element(
        &self,
        tab_id: &str,
        reference: &str,
        selector: &str,
        button: &str,
        click_count: i32,
    ) -> Result<(f64, f64), String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let (x, y, _) = self.resolve_element_center(&sid, reference, selector).await?;
        let btn = match button {
            "right" => "right",
            "middle" => "middle",
            _ => "left",
        };
        self.dispatch_click(&sid, x, y, btn, click_count.clamp(1, 2))
            .await?;
        Ok((x, y))
    }

    pub async fn hover_element(
        &self,
        tab_id: &str,
        reference: &str,
        selector: &str,
    ) -> Result<(f64, f64), String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let (x, y, _) = self.resolve_element_center(&sid, reference, selector).await?;
        self.dispatch_mouse(&sid, "mouseMoved", x, y, "none", 0)
            .await?;
        Ok((x, y))
    }

    pub async fn click_text(
        &self,
        tab_id: &str,
        text: &str,
        exact: bool,
    ) -> Result<(f64, f64), String> {
        const JS: &str = r#"(function(needle, exact) {
  const skip = new Set(['SCRIPT', 'STYLE', 'NOSCRIPT', 'TEMPLATE', 'HEAD', 'META', 'LINK']);
  const needleLower = needle.toLowerCase();
  const getText = (el) => {
    const raw = (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA')
      ? (el.value || '')
      : (el.innerText || el.textContent || '');
    return raw.trim().replace(/\s+/g, ' ');
  };
  const matches = (t) => t && (exact ? t === needle : t.toLowerCase().includes(needleLower));
  const better = (a, b) => {
    for (let i = 0; i < a.length; i++) {
      if (a[i] !== b[i]) return a[i] > b[i];
    }
    return false;
  };
  let best = null;
  let bestScore = null;
  for (const el of document.querySelectorAll('*')) {
    if (skip.has(el.tagName)) continue;
    const t = getText(el);
    if (!matches(t)) continue;
    const cs = getComputedStyle(el);
    if (cs.display === 'none' || cs.visibility === 'hidden' || parseFloat(cs.opacity) === 0) continue;
    const r = el.getBoundingClientRect();
    if (r.width <= 0 || r.height <= 0) continue;
    const hasChildMatch = Array.from(el.children).some((c) => {
      if (skip.has(c.tagName)) return false;
      const cr = c.getBoundingClientRect();
      return cr.width > 0 && cr.height > 0 && matches(getText(c));
    });
    const leaf = hasChildMatch ? 0 : 1;
    const clickable = (el.closest('a,button,label,summary,[role="button"],[role="link"],[role="tab"],[role="menuitem"],[role="option"],[onclick]')
      || el.matches('input[type="button"],input[type="submit"]')
      || cs.cursor === 'pointer') ? 1 : 0;
    const exactMatch = t === needle ? 1 : 0;
    const score = [leaf, clickable, exactMatch, -t.length, -(r.width * r.height)];
    if (!bestScore || better(score, bestScore)) {
      best = el;
      bestScore = score;
    }
  }
  if (!best) return null;
  best.scrollIntoView({block: 'center', inline: 'center'});
  const r = best.getBoundingClientRect();
  return {x: r.left + r.width / 2, y: r.top + r.height / 2};
})"#;
        if text.is_empty() {
            return Err("text is required".to_string());
        }
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let text_js = Self::js_quote(text)?;
        let val = self.eval_value(&sid, &format!("{JS}({text_js}, {exact})")).await?;
        let (x, y) = Self::extract_xy(&val)
            .ok_or_else(|| format!("visible element not found for text: {text}"))?;
        self.dispatch_click(&sid, x, y, "left", 1).await?;
        Ok((x, y))
    }

    pub async fn type_into(
        &self,
        tab_id: &str,
        reference: &str,
        selector: &str,
        text: &str,
        clear: bool,
        submit: bool,
    ) -> Result<(), String> {
        const SELECT_ALL_JS: &str = r#"(() => {
  const el = document.activeElement;
  if (!el) return;
  if (typeof el.select === 'function') {
    el.select();
  } else if (el.isContentEditable) {
    const range = document.createRange();
    range.selectNodeContents(el);
    const sel = window.getSelection();
    sel.removeAllRanges();
    sel.addRange(range);
  }
})()"#;
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        if !reference.trim().is_empty() || !selector.is_empty() {
            let (x, y, _) = self.resolve_element_center(&sid, reference, selector).await?;
            self.dispatch_click(&sid, x, y, "left", 1).await?;
        }
        if clear {
            let _ = self.eval_value(&sid, SELECT_ALL_JS).await;
            self.dispatch_key(&sid, "Backspace").await?;
        }
        if !text.is_empty() {
            self.conn
                .call(&sid, "Input.insertText", Some(json!({"text": text})), CALL_TIMEOUT)
                .await?;
        }
        if submit {
            self.dispatch_key(&sid, "Enter").await?;
        }
        Ok(())
    }

    pub async fn scroll(
        &self,
        tab_id: &str,
        direction: &str,
        amount: f64,
        selector: &str,
    ) -> Result<(), String> {
        const JS: &str = r#"(function(dir, amt, sel) {
  const el = sel ? document.querySelector(sel) : null;
  if (sel && !el) return false;
  const target = el || document.scrollingElement || document.documentElement;
  if (dir === 'top') {
    if (el) el.scrollTop = 0; else window.scrollTo(window.scrollX, 0);
  } else if (dir === 'bottom') {
    if (el) el.scrollTop = el.scrollHeight; else window.scrollTo(window.scrollX, target.scrollHeight);
  } else if (dir === 'down') {
    if (el) el.scrollBy(0, amt); else window.scrollBy(0, amt);
  } else if (dir === 'up') {
    if (el) el.scrollBy(0, -amt); else window.scrollBy(0, -amt);
  } else if (dir === 'right') {
    if (el) el.scrollBy(amt, 0); else window.scrollBy(amt, 0);
  } else if (dir === 'left') {
    if (el) el.scrollBy(-amt, 0); else window.scrollBy(-amt, 0);
  }
  return true;
})"#;
        if !matches!(direction, "down" | "up" | "left" | "right" | "top" | "bottom") {
            return Err(format!("invalid scroll direction: {direction}"));
        }
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let dist = if amount > 0.0 && amount.is_finite() {
            amount
        } else {
            500.0
        };
        let dir_js = Self::js_quote(direction)?;
        let sel_js = Self::js_quote(selector)?;
        let ok = self
            .eval_value(&sid, &format!("{JS}({dir_js}, {dist}, {sel_js})"))
            .await?
            .as_bool()
            .unwrap_or(false);
        if !ok {
            return Err(format!("element not found for selector: {selector}"));
        }
        Ok(())
    }

    pub async fn drag(
        &self,
        tab_id: &str,
        from_x: f64,
        from_y: f64,
        to_x: f64,
        to_y: f64,
    ) -> Result<(), String> {
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        self.dispatch_mouse(&sid, "mouseMoved", from_x, from_y, "none", 0)
            .await?;
        self.dispatch_mouse(&sid, "mousePressed", from_x, from_y, "left", 1)
            .await?;
        let steps = 10_u32;
        for i in 1..=steps {
            let t = f64::from(i) / f64::from(steps);
            let x = from_x + (to_x - from_x) * t;
            let y = from_y + (to_y - from_y) * t;
            self.conn
                .call(
                    &sid,
                    "Input.dispatchMouseEvent",
                    Some(json!({
                        "type": "mouseMoved",
                        "x": x,
                        "y": y,
                        "button": "left",
                        "buttons": 1,
                        "clickCount": 0,
                    })),
                    CALL_TIMEOUT,
                )
                .await?;
        }
        self.dispatch_mouse(&sid, "mouseReleased", to_x, to_y, "left", 1)
            .await?;
        Ok(())
    }

    pub async fn select_option(
        &self,
        tab_id: &str,
        reference: &str,
        selector: &str,
        value: &str,
        label: &str,
    ) -> Result<String, String> {
        const SELECT_FN: &str = r#"function(val, lbl) {
  if (!this || this.tagName !== 'SELECT') return {err: 'element is not a <select>'};
  const opts = Array.from(this.options || []);
  let match = null;
  if (val) match = opts.find((o) => o.value === val);
  if (!match && lbl) {
    const target = lbl.trim();
    match = opts.find((o) => (o.textContent || '').trim() === target);
    if (!match) {
      const lower = target.toLowerCase();
      match = opts.find((o) => (o.textContent || '').trim().toLowerCase() === lower);
    }
  }
  if (!match && !val && !lbl) match = opts.find((o) => o.value === '');
  if (!match) return {err: 'option not found'};
  this.value = match.value;
  match.selected = true;
  this.dispatchEvent(new Event('input', {bubbles: true}));
  this.dispatchEvent(new Event('change', {bubbles: true}));
  return {value: match.value};
}"#;
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let res = if let Some(backend_id) = Self::parse_backend_node_id(reference) {
            let obj_id = self.resolve_node_object_id(&sid, backend_id).await?;
            self.call_fn_on(
                &sid,
                &obj_id,
                SELECT_FN,
                json!([{"value": value}, {"value": label}]),
            )
            .await?
        } else if !selector.is_empty() {
            let sel_js = Self::js_quote(selector)?;
            let val_js = Self::js_quote(value)?;
            let lbl_js = Self::js_quote(label)?;
            let expr = format!(
                "((sel, val, lbl, fn) => {{ const el = document.querySelector(sel); if (!el) return {{err: 'element not found'}}; return fn.call(el, val, lbl); }})({sel_js}, {val_js}, {lbl_js}, {SELECT_FN})"
            );
            self.eval_value(&sid, &expr).await?
        } else if !reference.trim().is_empty() {
            return Err(format!("invalid element reference: {reference}"));
        } else {
            return Err("reference or selector is required".to_string());
        };
        if let Some(err) = res.get("err").and_then(Value::as_str) {
            return Err(err.to_string());
        }
        Ok(res
            .get("value")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string())
    }

    pub async fn fill_form(
        &self,
        tab_id: &str,
        fields: &[(String, String)],
    ) -> Result<usize, String> {
        const SET_FIELD_FN: &str = r#"function(val) {
  if (!this) return false;
  const tag = this.tagName;
  if (tag === 'SELECT') {
    const opts = Array.from(this.options || []);
    const m = opts.find((o) => o.value === val || (o.textContent || '').trim() === val.trim());
    if (!m) return false;
    this.value = m.value;
  } else if (tag === 'INPUT' && (this.type === 'checkbox' || this.type === 'radio')) {
    this.checked = val === 'true' || val === '1' || val === 'on' || val === 'yes';
  } else if (tag === 'INPUT' || tag === 'TEXTAREA') {
    const proto = tag === 'TEXTAREA' ? HTMLTextAreaElement.prototype : HTMLInputElement.prototype;
    const setter = Object.getOwnPropertyDescriptor(proto, 'value')?.set;
    if (setter) setter.call(this, val);
    else this.value = val;
  } else if (this.isContentEditable) {
    this.focus();
    this.textContent = val;
  } else {
    return false;
  }
  this.dispatchEvent(new Event('input', {bubbles: true}));
  this.dispatchEvent(new Event('change', {bubbles: true}));
  return true;
}"#;
        const FIND_AND_SET_FN: &str = r#"(function(target, val, setFn) {
  let el = null;
  try {
    el = document.querySelector(target);
  } catch (_) {}
  if (!el) {
    const lower = target.toLowerCase();
    const inputs = Array.from(document.querySelectorAll('input, textarea, select, [contenteditable="true"]'));
    const attrs = (e) => [
      e.getAttribute('name') || '',
      e.id || '',
      e.getAttribute('placeholder') || '',
      e.getAttribute('aria-label') || '',
    ];
    el = inputs.find((e) => attrs(e).includes(target))
      || inputs.find((e) => attrs(e).some((a) => a.toLowerCase() === lower));
  }
  if (!el) return false;
  return setFn.call(el, val);
})"#;
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let mut filled = 0_usize;
        for (target, value) in fields {
            if let Some(backend_id) = Self::parse_backend_node_id(target) {
                if let Ok(obj_id) = self.resolve_node_object_id(&sid, backend_id).await
                    && self
                        .call_fn_on(&sid, &obj_id, SET_FIELD_FN, json!([{"value": value}]))
                        .await
                        .ok()
                        .and_then(|v| v.as_bool())
                        .unwrap_or(false)
                {
                    filled += 1;
                }
                continue;
            }
            let target_js = Self::js_quote(target)?;
            let val_js = Self::js_quote(value)?;
            let ok = self
                .eval_value(&sid, &format!("{FIND_AND_SET_FN}({target_js}, {val_js}, {SET_FIELD_FN})"))
                .await?
                .as_bool()
                .unwrap_or(false);
            if ok {
                filled += 1;
            }
        }
        Ok(filled)
    }

    pub async fn read_page(
        &self,
        tab_id: &str,
        selector: &str,
        max_chars: usize,
    ) -> Result<String, String> {
        const JS: &str = r#"(function(sel) {
  const el = sel ? document.querySelector(sel) : document.body;
  if (!el) return null;
  return (el.innerText || '').trim();
})"#;
        self.touch();
        let tid = self.resolve_tab_id(tab_id).await?;
        let sid = self.ensure_session(&tid).await?;
        let sel_js = Self::js_quote(selector)?;
        let val = self.eval_value(&sid, &format!("{JS}({sel_js})")).await?;
        if val.is_null() && !selector.is_empty() {
            return Err(format!("element not found for selector: {selector}"));
        }
        let limit = if max_chars == 0 { MAX_TEXT } else { max_chars };
        let body = Self::truncate_chars(val.as_str().unwrap_or_default(), limit);
        let info = self.describe_tab(&tid, &sid).await;
        let mut head = format!("Tab {}: {}\nURL: {}\n", info.id, info.title, info.url);
        if !info.dialog.is_empty() {
            head.push_str(&format!("Dialog: {}\n", info.dialog));
        }
        Ok(format!("{head}\n{body}"))
    }

    pub async fn extract(
        &self,
        tab_id: &str,
        selector: &str,
        attr: &str,
        limit: usize,
    ) -> Result<Vec<String>, String> {
        const JS: &str = r#"(function(sel, attr, cap) {
  const out = [];
  for (const el of document.querySelectorAll(sel)) {
    if (out.length >= cap) break;
    let v;
    if (!attr || attr === 'text' || attr === 'innerText') {
      v = el.innerText;
    } else if (attr === 'textContent') {
      v = el.textContent;
    } else if (attr === 'html' || attr === 'innerHTML') {
      v = el.innerHTML;
    } else if (attr === 'outerHTML') {
      v = el.outerHTML;
    } else if (attr === 'value' && 'value' in el) {
      v = el.value;
    } else {
      v = el.getAttribute(attr);
    }
    if (v !== null && v !== undefined) {
      const s = String(v).trim();
      if (s) out.push(s);
    }
  }
  return out;
})"#;
        if selector.is_empty() {
            return Err("selector is required".to_string());
        }
        self.touch();
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let sel_js = Self::js_quote(selector)?;
        let attr_js = Self::js_quote(attr)?;
        let cap = if limit == 0 { 100 } else { limit };
        let val = self
            .eval_value(&sid, &format!("{JS}({sel_js}, {attr_js}, {cap})"))
            .await?;
        let out = val
            .as_array()
            .map(|arr| {
                arr.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        Ok(out)
    }

    pub async fn find(
        &self,
        tab_id: &str,
        text: &str,
        role: &str,
        selector: &str,
    ) -> Result<String, String> {
        const JS: &str = r#"(function(sel, text, role) {
  const textLower = text.toLowerCase();
  const roleLower = role.toLowerCase();
  const out = [];
  for (const el of document.querySelectorAll(sel)) {
    if (out.length >= 100) break;
    const r = (el.getAttribute('role') || '').trim();
    if (roleLower && r.toLowerCase() !== roleLower) continue;
    const snippet = (el.innerText || el.value || el.getAttribute('aria-label') || '').trim().replace(/\s+/g, ' ').slice(0, 120);
    if (textLower && !snippet.toLowerCase().includes(textLower)) continue;
    let desc = el.tagName.toLowerCase();
    if (el.id) desc += '#' + el.id;
    const cls = Array.from(el.classList || []).slice(0, 3);
    if (cls.length) desc += '.' + cls.join('.');
    if (r) desc += '[role="' + r + '"]';
    const nm = el.getAttribute('name');
    if (nm) desc += '[name="' + nm + '"]';
    if (snippet) desc += ' ' + JSON.stringify(snippet);
    out.push(desc);
  }
  return out.join('\n');
})"#;
        self.touch();
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        if !selector.is_empty() {
            let sel_js = Self::js_quote(selector)?;
            let text_js = Self::js_quote(text)?;
            let role_js = Self::js_quote(role)?;
            let val = self
                .eval_value(&sid, &format!("{JS}({sel_js}, {text_js}, {role_js})"))
                .await?;
            return Ok(Self::truncate_chars(val.as_str().unwrap_or_default(), MAX_TEXT));
        }

        let ax = self
            .conn
            .call(&sid, "Accessibility.getFullAXTree", Some(json!({})), CALL_TIMEOUT)
            .await?;
        let Some(nodes) = ax.get("nodes").and_then(Value::as_array) else {
            return Ok(String::new());
        };
        let text_lower = text.to_lowercase();
        let mut out = String::new();
        for n in nodes {
            if n.get("ignored").and_then(Value::as_bool).unwrap_or(false) {
                continue;
            }
            let node_role = n
                .get("role")
                .and_then(|r| r.get("value"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            if node_role.is_empty()
                || matches!(node_role, "generic" | "none" | "presentation" | "InlineTextBox")
            {
                continue;
            }
            if !role.is_empty() && !node_role.eq_ignore_ascii_case(role) {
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
            if !text_lower.is_empty()
                && !name.to_lowercase().contains(&text_lower)
                && !val.to_lowercase().contains(&text_lower)
            {
                continue;
            }
            if name.is_empty() && val.is_empty() && role.is_empty() {
                continue;
            }
            let dom_id = n.get("backendDOMNodeId").and_then(Value::as_i64).unwrap_or(0);
            let val_part = if val.is_empty() {
                String::new()
            } else {
                format!(" = {val:?}")
            };
            let line = if dom_id > 0 {
                format!("[e{dom_id}] {node_role} {name:?}{val_part}\n")
            } else {
                format!("{node_role} {name:?}{val_part}\n")
            };
            if out.len() + line.len() > MAX_TEXT {
                out.push_str("... (truncated)\n");
                break;
            }
            out.push_str(&line);
        }
        Ok(out)
    }

    pub async fn wait_for(
        &self,
        tab_id: &str,
        text: &str,
        selector: &str,
        url_contains: &str,
        timeout_ms: u64,
    ) -> Result<String, String> {
        const JS: &str = r#"(function(text, sel, urlPart) {
  if (urlPart && !location.href.includes(urlPart)) return null;
  if (sel && !document.querySelector(sel)) return null;
  if (text) {
    const body = (document.body && document.body.innerText) || '';
    if (!body.includes(text)) return null;
  }
  return location.href;
})"#;
        if text.is_empty() && selector.is_empty() && url_contains.is_empty() {
            return Err("text, selector, or url_contains is required".to_string());
        }
        self.touch();
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let text_js = Self::js_quote(text)?;
        let sel_js = Self::js_quote(selector)?;
        let url_js = Self::js_quote(url_contains)?;
        let expr = format!("{JS}({text_js}, {sel_js}, {url_js})");
        let timeout = Duration::from_millis(timeout_ms.clamp(500, 30_000));
        let deadline = Instant::now() + timeout;
        loop {
            if let Ok(Value::String(url)) = self.eval_value(&sid, &expr).await {
                return Ok(url);
            }
            if Instant::now() >= deadline {
                return Err(format!(
                    "timeout after {}ms waiting for condition",
                    timeout.as_millis()
                ));
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    }

    pub async fn upload_file(
        &self,
        tab_id: &str,
        reference: &str,
        selector: &str,
        files: &[String],
    ) -> Result<(), String> {
        self.upload_file_with_timeout(tab_id, reference, selector, files, FILE_CHOOSER_TIMEOUT)
            .await
    }

    async fn upload_file_with_timeout(
        &self,
        tab_id: &str,
        reference: &str,
        selector: &str,
        files: &[String],
        chooser_timeout: Duration,
    ) -> Result<(), String> {
        const IS_FILE_INPUT_FN: &str =
            "function() { return this.tagName === 'INPUT' && this.type === 'file'; }";
        const CHECK_SEL_JS: &str = r#"(function(sel) {
  const el = document.querySelector(sel);
  if (!el) return null;
  return el.tagName === 'INPUT' && el.type === 'file';
})"#;
        if files.is_empty() {
            return Err("at least one file is required".to_string());
        }
        self.touch();
        let _fg = self.fg_lock.lock().await;
        let tid = self.resolve_tab_id(tab_id).await?;
        let sid = self.ensure_session(&tid).await?;
        let _ = self
            .conn
            .call(
                "",
                "Target.activateTarget",
                Some(json!({"targetId": tid})),
                Duration::from_secs(5),
            )
            .await;

        if let Some(backend_id) = Self::parse_backend_node_id(reference) {
            let obj_id = self.resolve_node_object_id(&sid, backend_id).await?;
            let is_input = self
                .call_fn_on(&sid, &obj_id, IS_FILE_INPUT_FN, json!([]))
                .await?
                .as_bool()
                .unwrap_or(false);
            if is_input {
                self.conn
                    .call(
                        &sid,
                        "DOM.setFileInputFiles",
                        Some(json!({"backendNodeId": backend_id, "files": files})),
                        CALL_TIMEOUT,
                    )
                    .await?;
                return Ok(());
            }
            return self
                .upload_via_file_chooser(&sid, reference, "", files, chooser_timeout)
                .await;
        }
        if !selector.is_empty() {
            let sel_js = Self::js_quote(selector)?;
            let check = self
                .eval_value(&sid, &format!("{CHECK_SEL_JS}({sel_js})"))
                .await?;
            if check.is_null() {
                return Err(format!("element not found for selector: {selector}"));
            }
            if check.as_bool().unwrap_or(false) {
                let doc = self
                    .conn
                    .call(&sid, "DOM.getDocument", Some(json!({"depth": 0})), CALL_TIMEOUT)
                    .await?;
                let root_id = doc
                    .get("root")
                    .and_then(|r| r.get("nodeId"))
                    .and_then(Value::as_i64)
                    .ok_or("getDocument missing root nodeId")?;
                let q = self
                    .conn
                    .call(
                        &sid,
                        "DOM.querySelector",
                        Some(json!({"nodeId": root_id, "selector": selector})),
                        CALL_TIMEOUT,
                    )
                    .await?;
                let node_id = q.get("nodeId").and_then(Value::as_i64).unwrap_or(0);
                if node_id <= 0 {
                    return Err(format!("element not found for selector: {selector}"));
                }
                self.conn
                    .call(
                        &sid,
                        "DOM.setFileInputFiles",
                        Some(json!({"nodeId": node_id, "files": files})),
                        CALL_TIMEOUT,
                    )
                    .await?;
                return Ok(());
            }
            return self
                .upload_via_file_chooser(&sid, "", selector, files, chooser_timeout)
                .await;
        }
        if !reference.trim().is_empty() {
            return Err(format!("invalid element reference: {reference}"));
        }
        Err("reference or selector is required".to_string())
    }

    async fn upload_via_file_chooser(
        &self,
        sid: &str,
        reference: &str,
        selector: &str,
        files: &[String],
        timeout: Duration,
    ) -> Result<(), String> {
        // Subscribe before enabling/clicking so synchronous fileChooserOpened events are never missed.
        let mut events = self.conn.subscribe();
        self.conn
            .call(
                sid,
                "Page.setInterceptFileChooserDialog",
                Some(json!({"enabled": true})),
                CALL_TIMEOUT,
            )
            .await?;

        let result = async {
            let (x, y, _) = self.resolve_element_center(sid, reference, selector).await?;
            self.dispatch_click(sid, x, y, "left", 1).await?;

            let target = if !reference.is_empty() {
                reference
            } else {
                selector
            };
            let deadline = tokio::time::Instant::now() + timeout;
            let chooser_backend_id = loop {
                match tokio::time::timeout_at(deadline, events.recv()).await {
                    Ok(Ok(ev)) => {
                        if ev.method != "Page.fileChooserOpened" || ev.session_id != sid {
                            continue;
                        }
                        let backend_id = ev
                            .params
                            .get("backendNodeId")
                            .and_then(Value::as_i64)
                            .unwrap_or(0);
                        if backend_id <= 0 {
                            return Err(
                                "the page opened a file chooser without a file input".to_string()
                            );
                        }
                        let mode = ev
                            .params
                            .get("mode")
                            .and_then(Value::as_str)
                            .unwrap_or_default();
                        if mode == "selectSingle" && files.len() > 1 {
                            return Err("this input takes one file".to_string());
                        }
                        break backend_id;
                    }
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Lagged(_))) => continue,
                    Ok(Err(tokio::sync::broadcast::error::RecvError::Closed)) => {
                        return Err("the browser closed".to_string());
                    }
                    Err(_) => {
                        return Err(format!(
                            "clicking {target} opened no file chooser; snapshot again and pick the upload button or the file input"
                        ));
                    }
                }
            };

            self.conn
                .call(
                    sid,
                    "DOM.setFileInputFiles",
                    Some(json!({"backendNodeId": chooser_backend_id, "files": files})),
                    CALL_TIMEOUT,
                )
                .await?;
            Ok(())
        }
        .await;

        let _ = self
            .conn
            .call(
                sid,
                "Page.setInterceptFileChooserDialog",
                Some(json!({"enabled": false})),
                Duration::from_secs(2),
            )
            .await;

        result
    }

    pub async fn captcha_check(&self, tab_id: &str) -> Result<Value, String> {
        const JS: &str = r#"(() => {
  const checks = [
    ['recaptcha', '.g-recaptcha, iframe[src*="recaptcha"], textarea[name="g-recaptcha-response"], [data-sitekey][id*="recaptcha"]'],
    ['hcaptcha', '.h-captcha, iframe[src*="hcaptcha.com"], [data-hcaptcha-widget-id], textarea[name="h-captcha-response"]'],
    ['turnstile', '.cf-turnstile, iframe[src*="challenges.cloudflare.com/turnstile"], input[name="cf-turnstile-response"]'],
    ['altcha', 'altcha-widget, [data-altcha], input[name="altcha"]'],
  ];
  let kind = '';
  let count = 0;
  for (const [name, sel] of checks) {
    const n = document.querySelectorAll(sel).length;
    if (n > 0) {
      if (!kind) kind = name;
      count += n;
    }
  }
  return {detected: count > 0, kind, count};
})()"#;
        self.touch();
        let sid = self.ensure_session(&self.resolve_tab_id(tab_id).await?).await?;
        let val = self.eval_value(&sid, JS).await?;
        if val.is_object() {
            Ok(val)
        } else {
            Ok(json!({"detected": false, "kind": "", "count": 0}))
        }
    }

    async fn resolve_element_center(
        &self,
        sid: &str,
        reference: &str,
        selector: &str,
    ) -> Result<(f64, f64, Option<i64>), String> {
        const RECT_FN: &str = r#"function() {
  const r = this.getBoundingClientRect();
  if (!r) return null;
  return {x: r.left + r.width / 2, y: r.top + r.height / 2};
}"#;
        const SEL_JS: &str = r#"(function(sel) {
  const el = document.querySelector(sel);
  if (!el) return null;
  el.scrollIntoView({block: 'center', inline: 'center'});
  const r = el.getBoundingClientRect();
  return {x: r.left + r.width / 2, y: r.top + r.height / 2};
})"#;
        if let Some(backend_id) = Self::parse_backend_node_id(reference) {
            let _ = self
                .conn
                .call(
                    sid,
                    "DOM.scrollIntoViewIfNeeded",
                    Some(json!({"backendNodeId": backend_id})),
                    CALL_TIMEOUT,
                )
                .await;
            if let Ok(bm) = self
                .conn
                .call(
                    sid,
                    "DOM.getBoxModel",
                    Some(json!({"backendNodeId": backend_id})),
                    CALL_TIMEOUT,
                )
                .await
                && let Some(content) = bm
                    .get("model")
                    .and_then(|m| m.get("content"))
                    .and_then(Value::as_array)
                && content.len() >= 8
            {
                let q: Vec<f64> = content.iter().take(8).filter_map(Value::as_f64).collect();
                if q.len() == 8 {
                    let x = (q[0] + q[2] + q[4] + q[6]) / 4.0;
                    let y = (q[1] + q[3] + q[5] + q[7]) / 4.0;
                    if x.is_finite() && y.is_finite() {
                        return Ok((x, y, Some(backend_id)));
                    }
                }
            }
            let obj_id = self.resolve_node_object_id(sid, backend_id).await?;
            let val = self.call_fn_on(sid, &obj_id, RECT_FN, json!([])).await?;
            let (x, y) = Self::extract_xy(&val)
                .ok_or_else(|| format!("element e{backend_id} has no bounding box"))?;
            return Ok((x, y, Some(backend_id)));
        }
        if !selector.is_empty() {
            let sel_js = Self::js_quote(selector)?;
            let val = self.eval_value(sid, &format!("{SEL_JS}({sel_js})")).await?;
            let (x, y) = Self::extract_xy(&val)
                .ok_or_else(|| format!("element not found for selector: {selector}"))?;
            return Ok((x, y, None));
        }
        if !reference.trim().is_empty() {
            return Err(format!("invalid element reference: {reference}"));
        }
        Err("reference or selector is required".to_string())
    }

    async fn resolve_node_object_id(
        &self,
        sid: &str,
        backend_node_id: i64,
    ) -> Result<String, String> {
        let r = self
            .conn
            .call(
                sid,
                "DOM.resolveNode",
                Some(json!({"backendNodeId": backend_node_id})),
                CALL_TIMEOUT,
            )
            .await?;
        r.get("object")
            .and_then(|o| o.get("objectId"))
            .and_then(Value::as_str)
            .map(str::to_string)
            .ok_or_else(|| format!("resolveNode missing objectId for e{backend_node_id}"))
    }

    async fn eval_value(&self, sid: &str, expr: &str) -> Result<Value, String> {
        let r = self
            .conn
            .call(
                sid,
                "Runtime.evaluate",
                Some(json!({
                    "expression": expr,
                    "returnByValue": true,
                    "awaitPromise": true,
                })),
                CALL_TIMEOUT,
            )
            .await?;
        Self::extract_eval_result(&r)
    }

    async fn call_fn_on(
        &self,
        sid: &str,
        object_id: &str,
        fn_decl: &str,
        args: Value,
    ) -> Result<Value, String> {
        let r = self
            .conn
            .call(
                sid,
                "Runtime.callFunctionOn",
                Some(json!({
                    "objectId": object_id,
                    "functionDeclaration": fn_decl,
                    "arguments": args,
                    "returnByValue": true,
                })),
                CALL_TIMEOUT,
            )
            .await?;
        Self::extract_eval_result(&r)
    }

    async fn dispatch_mouse(
        &self,
        sid: &str,
        ty: &str,
        x: f64,
        y: f64,
        button: &str,
        click_count: i32,
    ) -> Result<(), String> {
        self.conn
            .call(
                sid,
                "Input.dispatchMouseEvent",
                Some(json!({
                    "type": ty,
                    "x": x,
                    "y": y,
                    "button": button,
                    "clickCount": click_count,
                })),
                CALL_TIMEOUT,
            )
            .await?;
        Ok(())
    }

    async fn dispatch_click(
        &self,
        sid: &str,
        x: f64,
        y: f64,
        button: &str,
        click_count: i32,
    ) -> Result<(), String> {
        self.dispatch_mouse(sid, "mouseMoved", x, y, button, 0)
            .await?;
        for c in 1..=click_count {
            self.dispatch_mouse(sid, "mousePressed", x, y, button, c)
                .await?;
            self.dispatch_mouse(sid, "mouseReleased", x, y, button, c)
                .await?;
        }
        Ok(())
    }

    async fn dispatch_key(&self, sid: &str, key: &str) -> Result<(), String> {
        let (norm_key, code, vk, text) = match key {
            "Enter" | "Return" => ("Enter", Some("Enter"), Some(13), Some("\r")),
            "Backspace" => ("Backspace", Some("Backspace"), Some(8), None),
            "Tab" => ("Tab", Some("Tab"), Some(9), None),
            "Escape" | "Esc" => ("Escape", Some("Escape"), Some(27), None),
            "Delete" => ("Delete", Some("Delete"), Some(46), None),
            "Space" | " " => (" ", Some("Space"), Some(32), Some(" ")),
            "ArrowLeft" => ("ArrowLeft", Some("ArrowLeft"), Some(37), None),
            "ArrowUp" => ("ArrowUp", Some("ArrowUp"), Some(38), None),
            "ArrowRight" => ("ArrowRight", Some("ArrowRight"), Some(39), None),
            "ArrowDown" => ("ArrowDown", Some("ArrowDown"), Some(40), None),
            "Home" => ("Home", Some("Home"), Some(36), None),
            "End" => ("End", Some("End"), Some(35), None),
            "PageUp" => ("PageUp", Some("PageUp"), Some(33), None),
            "PageDown" => ("PageDown", Some("PageDown"), Some(34), None),
            other => (other, None, None, None),
        };
        for ty in ["keyDown", "keyUp"] {
            let mut params = json!({"type": ty, "key": norm_key});
            if let Some(obj) = params.as_object_mut() {
                if let Some(c) = code {
                    obj.insert("code".to_string(), json!(c));
                }
                if let Some(v) = vk {
                    obj.insert("windowsVirtualKeyCode".to_string(), json!(v));
                    obj.insert("nativeVirtualKeyCode".to_string(), json!(v));
                }
                if ty == "keyDown"
                    && let Some(t) = text
                {
                    obj.insert("text".to_string(), json!(t));
                }
            }
            self.conn
                .call(sid, "Input.dispatchKeyEvent", Some(params), CALL_TIMEOUT)
                .await?;
        }
        Ok(())
    }

    fn extract_eval_result(r: &Value) -> Result<Value, String> {
        if let Some(exc) = r.get("exceptionDetails") {
            let msg = exc
                .get("exception")
                .and_then(|e| e.get("description"))
                .and_then(Value::as_str)
                .or_else(|| exc.get("text").and_then(Value::as_str))
                .unwrap_or("js evaluation error");
            return Err(msg.to_string());
        }
        Ok(r.get("result")
            .and_then(|o| o.get("value"))
            .cloned()
            .unwrap_or(Value::Null))
    }

    fn parse_backend_node_id(reference: &str) -> Option<i64> {
        let trimmed = reference.trim();
        let digits = trimmed.strip_prefix('e').unwrap_or(trimmed);
        if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let id = digits.parse::<i64>().ok()?;
        (id > 0).then_some(id)
    }

    fn js_quote(s: &str) -> Result<String, String> {
        serde_json::to_string(s).map_err(|e| e.to_string())
    }

    fn extract_xy(val: &Value) -> Option<(f64, f64)> {
        let x = val.get("x").and_then(Value::as_f64)?;
        let y = val.get("y").and_then(Value::as_f64)?;
        (x.is_finite() && y.is_finite()).then_some((x, y))
    }

    fn truncate_chars(s: &str, max_chars: usize) -> String {
        if let Some((idx, _)) = s.char_indices().nth(max_chars) {
            let mut out = s[..idx].to_string();
            out.push_str("\n... (truncated)");
            out
        } else {
            s.to_string()
        }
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

    async fn prune_dead_tabs(&self) {
        let Ok(res) = self
            .conn
            .call("", "Target.getTargets", None, Duration::from_secs(5))
            .await
        else {
            return;
        };
        let live: HashSet<String> = res
            .get("targetInfos")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| t.get("targetId").and_then(Value::as_str).map(ToOwned::to_owned))
                    .collect()
            })
            .unwrap_or_default();
        let mut st = self.state.lock().unwrap();
        st.tabs.retain(|tid, _| live.contains(tid));
        if !st.current.is_empty() && !live.contains(&st.current) {
            st.current.clear();
        }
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
        let _attach = self.attach_lock.lock().await;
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

#[cfg(test)]
mod tests {
    use std::fs::File;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[cfg(unix)]
    type PipeHandle = std::os::fd::OwnedFd;
    #[cfg(windows)]
    type PipeHandle = std::os::windows::io::OwnedHandle;

    fn pipe_file<T: Into<PipeHandle>>(p: T) -> File {
        File::from(p.into())
    }

    fn open_pipe_conn() -> (Arc<cdppipe::Conn>, std::io::PipeWriter, std::io::PipeReader) {
        let (in_r, in_w) = std::io::pipe().unwrap();
        let (out_r, out_w) = std::io::pipe().unwrap();
        let conn = cdppipe::Conn::new(pipe_file(in_w), pipe_file(out_r));
        (conn, out_w, in_r)
    }

    #[tokio::test]
    async fn active_callback_fires_on_touch_and_idle_expiry() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        let hub = Hub::with_on_change(
            Duration::from_millis(40),
            Arc::new(move || {
                hits_cb.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let (conn, _keep_w, _keep_r) = open_pipe_conn();
        let b = hub.for_profile("p1", conn);

        assert_eq!(hits.load(Ordering::SeqCst), 0);
        assert!(hub.active().is_empty());

        b.touch();
        assert_eq!(hits.load(Ordering::SeqCst), 1);
        assert_eq!(hub.active(), vec!["p1".to_string()]);

        // Repeated touch while active must not spam notifications.
        b.touch();
        assert_eq!(hits.load(Ordering::SeqCst), 1);

        tokio::time::sleep(Duration::from_millis(80)).await;
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert!(hub.active().is_empty());
    }

    #[tokio::test]
    async fn conn_close_deactivates_and_evicts_browser_and_detach_clears_tab() {
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_cb = Arc::clone(&hits);
        let hub = Hub::with_on_change(
            Duration::from_secs(30),
            Arc::new(move || {
                hits_cb.fetch_add(1, Ordering::SeqCst);
            }),
        );
        let (conn, _keep_w, _keep_r) = open_pipe_conn();
        let b = hub.for_profile("p1", Arc::clone(&conn));
        b.touch();
        assert_eq!(hub.active(), vec!["p1".to_string()]);

        {
            let mut st = b.state.lock().unwrap();
            st.current = "t1".into();
            st.tabs.insert(
                "t1".into(),
                TabState {
                    target_id: "t1".into(),
                    session_id: "s1".into(),
                    last_snapshot: String::new(),
                    dialog: String::new(),
                    network: Vec::new(),
                    console: Vec::new(),
                },
            );
        }
        b.handle_event(&cdppipe::Event {
            method: "Target.detachedFromTarget".into(),
            session_id: String::new(),
            params: json!({"sessionId": "s1"}),
        });
        {
            let st = b.state.lock().unwrap();
            assert!(st.current.is_empty());
            assert!(st.tabs.is_empty());
        }

        conn.close();
        tokio::time::sleep(Duration::from_millis(30)).await;
        assert!(hub.active().is_empty());
        assert!(hub.browsers.lock().unwrap().is_empty());
        assert_eq!(hits.load(Ordering::SeqCst), 2);

        // Touching a closed Browser must not reactivate or emit spurious callbacks.
        b.touch();
        assert_eq!(hits.load(Ordering::SeqCst), 2);
        assert!(hub.active().is_empty());
    }

    type CdpCallLog = Arc<Mutex<Vec<(String, Value)>>>;

    fn spawn_mock_cdp<F>(mut handler: F) -> (Arc<Browser>, CdpCallLog)
    where
        F: FnMut(&str, &Value, &mut dyn FnMut(&str, &str, Value)) -> Value + Send + 'static,
    {
        use std::io::{BufRead, BufReader, Write};

        let (conn, mut cdp_w, cdp_r) = open_pipe_conn();
        let calls = Arc::new(Mutex::new(Vec::<(String, Value)>::new()));
        let calls_bg = Arc::clone(&calls);

        std::thread::spawn(move || {
            let mut br = BufReader::new(cdp_r);
            let mut buf = Vec::new();
            loop {
                buf.clear();
                match br.read_until(0u8, &mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {
                        if buf.last() == Some(&0) {
                            buf.pop();
                        }
                        let msg: Value = serde_json::from_slice(&buf).unwrap();
                        let id = msg["id"].as_u64().unwrap();
                        let method = msg["method"].as_str().unwrap_or_default().to_string();
                        let params = msg.get("params").cloned().unwrap_or(Value::Null);
                        calls_bg.lock().unwrap().push((method.clone(), params.clone()));

                        let mut emit = |ev_method: &str, sid: &str, ev_params: Value| {
                            let ev = json!({
                                "method": ev_method,
                                "sessionId": sid,
                                "params": ev_params,
                            });
                            let mut out = serde_json::to_vec(&ev).unwrap();
                            out.push(0);
                            let _ = cdp_w.write_all(&out);
                            let _ = cdp_w.flush();
                        };

                        let result = handler(&method, &params, &mut emit);
                        let resp = json!({"id": id, "result": result});
                        let mut out = serde_json::to_vec(&resp).unwrap();
                        out.push(0);
                        let _ = cdp_w.write_all(&out);
                        let _ = cdp_w.flush();
                    }
                }
            }
        });

        let hub = Hub::new(Duration::from_secs(30));
        let b = hub.for_profile("p1", conn);
        {
            let mut st = b.state.lock().unwrap();
            st.current = "t1".into();
            st.tabs.insert(
                "t1".into(),
                TabState {
                    target_id: "t1".into(),
                    session_id: "s1".into(),
                    last_snapshot: String::new(),
                    dialog: String::new(),
                    network: Vec::new(),
                    console: Vec::new(),
                },
            );
        }
        (b, calls)
    }

    #[tokio::test]
    async fn upload_file_direct_input_ref_and_selector_skip_file_chooser() {
        let (b, calls) = spawn_mock_cdp(|method, params, _emit| match method {
            "DOM.resolveNode" => json!({"object": {"objectId": "obj-1"}}),
            "Runtime.callFunctionOn" => json!({"result": {"value": true}}),
            "Runtime.evaluate" => json!({"result": {"value": true}}),
            "DOM.getDocument" => json!({"root": {"nodeId": 1}}),
            "DOM.querySelector" => json!({"nodeId": 55}),
            "DOM.setFileInputFiles" => {
                assert!(params.get("files").is_some());
                json!({})
            }
            _ => json!({}),
        });

        b.upload_file("", "e42", "", &["/tmp/a.mp4".into()])
            .await
            .unwrap();
        b.upload_file("", "", "input[type=file]", &["/tmp/b.mp4".into()])
            .await
            .unwrap();

        let log = calls.lock().unwrap();
        assert!(!log.iter().any(|(m, _)| m == "Page.setInterceptFileChooserDialog"));
        let set_calls: Vec<&Value> = log
            .iter()
            .filter(|(m, _)| m == "DOM.setFileInputFiles")
            .map(|(_, p)| p)
            .collect();
        assert_eq!(set_calls.len(), 2);
        assert_eq!(set_calls[0]["backendNodeId"], 42);
        assert_eq!(set_calls[1]["nodeId"], 55);
    }

    #[tokio::test]
    async fn upload_file_button_intercepts_dynamic_file_chooser_and_resets_intercept() {
        let (b, calls) = spawn_mock_cdp(|method, params, emit| match method {
            "DOM.resolveNode" => json!({"object": {"objectId": "obj-btn"}}),
            "Runtime.callFunctionOn" => json!({"result": {"value": false}}),
            "Runtime.evaluate" => {
                let expr = params["expression"].as_str().unwrap_or_default();
                if expr.contains("getBoundingClientRect") {
                    json!({"result": {"value": {"x": 120.0, "y": 240.0}}})
                } else {
                    json!({"result": {"value": false}})
                }
            }
            "DOM.getBoxModel" => json!({"model": {"content": [100, 200, 140, 200, 140, 240, 100, 240]}}),
            "Input.dispatchMouseEvent" => {
                if params["type"] == "mouseReleased" {
                    // Simulate Meta Business Suite creating a detached in-memory <input type=file>.
                    emit(
                        "Page.fileChooserOpened",
                        "s1",
                        json!({"mode": "selectMultiple", "backendNodeId": 777}),
                    );
                }
                json!({})
            }
            _ => json!({}),
        });

        let files = vec!["/tmp/ep1.mp4".to_string(), "/tmp/thumb.jpg".to_string()];
        b.upload_file("", "e99", "", &files).await.unwrap();
        b.upload_file("", "", "[aria-label='Add video']", &files)
            .await
            .unwrap();

        let log = calls.lock().unwrap();
        let intercept_states: Vec<bool> = log
            .iter()
            .filter(|(m, _)| m == "Page.setInterceptFileChooserDialog")
            .map(|(_, p)| p["enabled"].as_bool().unwrap())
            .collect();
        assert_eq!(intercept_states, vec![true, false, true, false]);

        let set_ids: Vec<i64> = log
            .iter()
            .filter(|(m, _)| m == "DOM.setFileInputFiles")
            .map(|(_, p)| p["backendNodeId"].as_i64().unwrap())
            .collect();
        assert_eq!(set_ids, vec![777, 777]);
    }

    #[tokio::test]
    async fn upload_file_chooser_errors_always_disable_intercept() {
        let emit_single = Arc::new(std::sync::atomic::AtomicBool::new(true));
        let emit_flag = Arc::clone(&emit_single);
        let (b, calls) = spawn_mock_cdp(move |method, params, emit| match method {
            "DOM.resolveNode" => json!({"object": {"objectId": "obj-btn"}}),
            "Runtime.callFunctionOn" => json!({"result": {"value": false}}),
            "DOM.getBoxModel" => json!({"model": {"content": [10, 10, 30, 10, 30, 30, 10, 30]}}),
            "Input.dispatchMouseEvent" => {
                if params["type"] == "mouseReleased" && emit_flag.load(Ordering::SeqCst) {
                    emit(
                        "Page.fileChooserOpened",
                        "s1",
                        json!({"mode": "selectSingle", "backendNodeId": 888}),
                    );
                }
                json!({})
            }
            _ => json!({}),
        });

        let err = b
            .upload_file_with_timeout(
                "",
                "e10",
                "",
                &["/tmp/a.mp4".into(), "/tmp/b.mp4".into()],
                Duration::from_millis(200),
            )
            .await
            .unwrap_err();
        assert!(err.contains("takes one file"), "unexpected err: {err}");

        emit_single.store(false, Ordering::SeqCst);
        let err = b
            .upload_file_with_timeout(
                "",
                "e10",
                "",
                &["/tmp/a.mp4".into()],
                Duration::from_millis(80),
            )
            .await
            .unwrap_err();
        assert!(
            err.contains("opened no file chooser"),
            "unexpected timeout err: {err}"
        );

        let log = calls.lock().unwrap();
        let intercept_states: Vec<bool> = log
            .iter()
            .filter(|(m, _)| m == "Page.setInterceptFileChooserDialog")
            .map(|(_, p)| p["enabled"].as_bool().unwrap())
            .collect();
        assert_eq!(intercept_states, vec![true, false, true, false]);
        assert!(!log.iter().any(|(m, _)| m == "DOM.setFileInputFiles"));
    }
}
