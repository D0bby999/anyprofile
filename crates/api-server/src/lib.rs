// SPDX-License-Identifier: AGPL-3.0-or-later

//! Local REST API, WebSocket mobile event stream, handoff coordination, and Streamable HTTP MCP server.

pub mod mcp;

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use browser_agent::automation::SavedFlow;
use core_service::CoreService;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use storage_core::store::ProfileFilter;
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::sync::{oneshot, watch};
use uuid::Uuid;

const SESSION_TTL_SECS: i64 = 120;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Handoff {
    pub profile_id: String,
    pub profile_name: String,
    pub reason: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub url: String,
    pub started_at: i64,
}

struct PendingHandoff {
    info: Handoff,
    done_tx: Option<oneshot::Sender<bool>>,
}

#[derive(Debug, Clone)]
struct SessionLease {
    profile_id: String,
    created_at: i64,
    last_seen: i64,
    records: Vec<Value>,
}

pub struct ServerState {
    pub svc: Arc<CoreService>,
    token_hash: RwLock<[u8; 32]>,
    handoffs: Mutex<HashMap<String, PendingHandoff>>,
    sessions: Mutex<HashMap<String, SessionLease>>,
    traces: Mutex<Vec<Value>>,
    on_handoff: Arc<dyn Fn() + Send + Sync>,
}

fn now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

impl ServerState {
    pub fn verify_auth(&self, headers: &HeaderMap) -> bool {
        let Some(raw) = headers.get("authorization").and_then(|v| v.to_str().ok()) else {
            return false;
        };
        let Some(tok) = raw.strip_prefix("Bearer ") else {
            return false;
        };
        let got: [u8; 32] = Sha256::digest(tok.trim().as_bytes()).into();
        let expected = *self.token_hash.read().unwrap();
        bool::from(got.ct_eq(&expected))
    }

    pub fn update_token(&self, token: &str) {
        let hash: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        *self.token_hash.write().unwrap() = hash;
    }

    pub fn push_trace(&self, entry: Value) {
        let mut t = self.traces.lock().unwrap();
        t.push(entry);
        if t.len() > 200 {
            let drain = t.len() - 200;
            t.drain(..drain);
        }
    }

    pub fn active_handoffs(&self) -> Vec<Handoff> {
        self.handoffs
            .lock()
            .unwrap()
            .values()
            .map(|h| h.info.clone())
            .collect()
    }

    pub fn start_handoff(
        &self,
        id: String,
        name: String,
        reason: String,
        url: String,
    ) -> oneshot::Receiver<bool> {
        let (tx, rx) = oneshot::channel();
        self.handoffs.lock().unwrap().insert(
            id.clone(),
            PendingHandoff {
                info: Handoff {
                    profile_id: id,
                    profile_name: name,
                    reason,
                    url,
                    started_at: now_secs(),
                },
                done_tx: Some(tx),
            },
        );
        (self.on_handoff)();
        rx
    }

    pub fn resolve_handoff(&self, id: &str, completed: bool) -> bool {
        let removed = self.handoffs.lock().unwrap().remove(id);
        if let Some(mut h) = removed {
            if let Some(tx) = h.done_tx.take() {
                let _ = tx.send(completed);
            }
            (self.on_handoff)();
            true
        } else {
            false
        }
    }

    pub fn release_lease(&self, profile_id: &str) {
        if let Ok(mut map) = self.sessions.lock() {
            map.retain(|_, s| s.profile_id != profile_id);
        }
    }

    fn prune_sessions_locked(map: &mut HashMap<String, SessionLease>, now: i64) {
        map.retain(|_, s| now - s.last_seen <= SESSION_TTL_SECS);
    }
}

pub struct ApiServer {
    pub port: u16,
    pub state: Arc<ServerState>,
    stop_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl ApiServer {
    pub async fn start(
        svc: Arc<CoreService>,
        port: u16,
        token: &str,
        on_handoff: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<Self, String> {
        let token_hash: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let state = Arc::new(ServerState {
            svc,
            token_hash: RwLock::new(token_hash),
            handoffs: Mutex::new(HashMap::new()),
            sessions: Mutex::new(HashMap::new()),
            traces: Mutex::new(Vec::new()),
            on_handoff: on_handoff.unwrap_or_else(|| Arc::new(|| {})),
        });

        let app = Router::new()
            .route("/v1/profiles", get(list_profiles))
            .route("/v1/profiles/{id}", get(get_profile))
            .route("/v1/profiles/{id}/start", post(start_profile))
            .route("/v1/profiles/{id}/stop", post(stop_profile))
            .route("/v1/flows", get(list_flows).post(save_flow))
            .route("/v1/flows/{name}", delete(delete_flow))
            .route("/v1/flows/{name}/run", post(run_flow))
            .route("/v1/sessions", post(create_session))
            .route("/v1/sessions/{id}/heartbeat", post(heartbeat_session))
            .route("/v1/sessions/{id}/record", get(session_record))
            .route("/v1/sessions/{id}", delete(release_session))
            .route("/v1/find", get(find_elements))
            .route("/v1/trace", get(get_trace))
            .route("/v1/act", post(act_step))
            .route("/v1/run", post(run_steps))
            .route("/v1/mobile/{id}/stream", get(mobile_stream_ws))
            .route(
                "/mcp",
                get(mcp::handle_get)
                    .post(mcp::handle_post)
                    .delete(mcp::handle_delete),
            )
            .with_state(Arc::clone(&state));

        let addr = SocketAddr::from(([127, 0, 0, 1], port));
        let ln = TcpListener::bind(addr)
            .await
            .map_err(|_| format!("API port {port} is already in use"))?;
        let bound_port = ln.local_addr().map_err(|e| e.to_string())?.port();

        let (stop_tx, mut stop_rx) = watch::channel(false);
        let task = tokio::spawn(async move {
            let _ = axum::serve(ln, app)
                .with_graceful_shutdown(async move {
                    let _ = stop_rx.changed().await;
                })
                .await;
        });

        Ok(Self {
            port: bound_port,
            state,
            stop_tx,
            task: Some(task),
        })
    }

    pub fn close(&self) {
        let _ = self.stop_tx.send(true);
    }

    pub async fn shutdown(mut self) {
        let _ = self.stop_tx.send(true);
        if let Some(h) = self.task.take() {
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), h).await;
        }
    }
}

impl Drop for ApiServer {
    fn drop(&mut self) {
        self.close();
    }
}

fn unauthorized() -> Response {
    (StatusCode::UNAUTHORIZED, Json(json!({"error": "unauthorized"}))).into_response()
}

async fn list_profiles(State(st): State<Arc<ServerState>>, headers: HeaderMap) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    match st.svc.list_profiles(&ProfileFilter::default()) {
        Ok(rows) => Json(rows).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e}))).into_response(),
    }
}

async fn get_profile(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    match st
        .svc
        .resolve_profile_id(&id)
        .and_then(|pid| st.svc.store.get_profile(&pid).map_err(|e| e.to_string()))
    {
        Ok(p) => Json(p).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({"error": e}))).into_response(),
    }
}

#[derive(Deserialize, Default)]
struct StartBody {
    #[serde(default)]
    headless: bool,
}

async fn start_profile(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    body: Option<Json<StartBody>>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let headless = body.map(|b| b.headless).unwrap_or(false);
    let pid = match st.svc.resolve_profile_id(&id) {
        Ok(p) => p,
        Err(e) => return (StatusCode::NOT_FOUND, Json(json!({"error": e}))).into_response(),
    };
    match st.svc.launcher.start(&pid, headless).await {
        Ok(info) => Json(info).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

async fn stop_profile(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let pid = match st.svc.resolve_profile_id(&id) {
        Ok(p) => p,
        Err(e) => return (StatusCode::NOT_FOUND, Json(json!({"error": e}))).into_response(),
    };
    match st.svc.launcher.stop(&pid).await {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e}))).into_response(),
    }
}

async fn list_flows(State(st): State<Arc<ServerState>>, headers: HeaderMap) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    match st.svc.flows.list() {
        Ok(list) => Json(list).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, Json(json!({"error": e}))).into_response(),
    }
}

async fn save_flow(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(flow): Json<SavedFlow>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    match st.svc.flows.save(flow) {
        Ok(f) => Json(f).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

async fn delete_flow(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    match st.svc.flows.delete(&name) {
        Ok(()) => Json(json!({"ok": true})).into_response(),
        Err(e) => (StatusCode::NOT_FOUND, Json(json!({"error": e}))).into_response(),
    }
}

async fn run_flow(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(name): Path<String>,
    body: Option<Json<Value>>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let flow = match st.svc.flows.load(&name) {
        Ok(f) => f,
        Err(e) => return (StatusCode::NOT_FOUND, Json(json!({"error": e}))).into_response(),
    };
    let req = body.map(|b| b.0).unwrap_or_else(|| json!({}));
    let profile = req
        .get("profile")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let mut results = Vec::new();
    for step in &flow.steps {
        let op = step
            .get("op")
            .or_else(|| step.get("action"))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let mut step_args = step.get("params").cloned().unwrap_or_else(|| step.clone());
        if let Some(obj) = step_args.as_object_mut()
            && !profile.is_empty()
            && !obj.contains_key("profile")
        {
            obj.insert("profile".into(), json!(profile));
        }
        match mcp::dispatch_tool(&st, op, &step_args).await {
            Ok(out) => results.push(json!({"op": op, "ok": true, "content": out})),
            Err(err) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"ok": false, "failedOp": op, "error": err, "results": results})),
                )
                    .into_response();
            }
        }
    }
    Json(json!({"ok": true, "flow": flow.name, "steps": results.len(), "results": results}))
        .into_response()
}

#[derive(Deserialize, Default)]
struct CreateSessionBody {
    #[serde(default)]
    profile: String,
}

async fn create_session(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    body: Option<Json<CreateSessionBody>>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let raw_profile = body.map(|b| b.0.profile).unwrap_or_default();
    let profile_id = if raw_profile.is_empty() {
        String::new()
    } else {
        st.svc
            .resolve_profile_id(&raw_profile)
            .unwrap_or(raw_profile)
    };
    let now = now_secs();
    let mut map = st.sessions.lock().unwrap();
    ServerState::prune_sessions_locked(&mut map, now);
    if !profile_id.is_empty() && map.values().any(|s| s.profile_id == profile_id) {
        return (
            StatusCode::CONFLICT,
            Json(json!({"error": format!("profile {profile_id} already leased by another session")})),
        )
            .into_response();
    }
    let sid = Uuid::new_v4().to_string();
    map.insert(
        sid.clone(),
        SessionLease {
            profile_id: profile_id.clone(),
            created_at: now,
            last_seen: now,
            records: Vec::new(),
        },
    );
    Json(json!({
        "sessionId": sid,
        "profile": profile_id,
        "ttlSeconds": SESSION_TTL_SECS,
    }))
    .into_response()
}

async fn heartbeat_session(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let now = now_secs();
    let mut map = st.sessions.lock().unwrap();
    ServerState::prune_sessions_locked(&mut map, now);
    let Some(lease) = map.get_mut(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("session {id} not found or expired")})),
        )
            .into_response();
    };
    lease.last_seen = now;
    Json(json!({"ok": true, "sessionId": id, "ttlSeconds": SESSION_TTL_SECS})).into_response()
}

async fn session_record(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let now = now_secs();
    let mut map = st.sessions.lock().unwrap();
    ServerState::prune_sessions_locked(&mut map, now);
    let Some(lease) = map.get(&id) else {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("session {id} not found or expired")})),
        )
            .into_response();
    };
    Json(json!({
        "sessionId": id,
        "profile": lease.profile_id,
        "createdAt": lease.created_at,
        "records": lease.records,
    }))
    .into_response()
}

async fn release_session(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let removed = st.sessions.lock().unwrap().remove(&id).is_some();
    if !removed {
        return (
            StatusCode::NOT_FOUND,
            Json(json!({"error": format!("session {id} not found")})),
        )
            .into_response();
    }
    Json(json!({"ok": true})).into_response()
}

#[derive(Deserialize, Default)]
struct FindQuery {
    #[serde(default)]
    profile: String,
    #[serde(default)]
    tab: String,
    #[serde(default)]
    query: String,
    #[serde(default)]
    text: String,
}

async fn find_elements(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Query(q): Query<FindQuery>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let needle = if !q.query.is_empty() { &q.query } else { &q.text };
    if q.profile.is_empty() {
        let f = ProfileFilter {
            query: needle.to_string(),
            ..Default::default()
        };
        return match st.svc.list_profiles(&f) {
            Ok(rows) => Json(json!({"matches": rows})).into_response(),
            Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
        };
    }
    let args = json!({"profile": q.profile, "tab": q.tab, "mode": "interactive"});
    match mcp::dispatch_tool(&st, "snapshot", &args).await {
        Ok(content) => {
            let txt = content
                .first()
                .and_then(|c| c.get("text"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let matches: Vec<&str> = txt
                .lines()
                .filter(|l| needle.is_empty() || l.to_ascii_lowercase().contains(&needle.to_ascii_lowercase()))
                .collect();
            Json(json!({"matches": matches})).into_response()
        }
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"error": e}))).into_response(),
    }
}

async fn get_trace(State(st): State<Arc<ServerState>>, headers: HeaderMap) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let list = st.traces.lock().unwrap().clone();
    Json(json!({"traces": list})).into_response()
}

#[derive(Deserialize)]
struct ActBody {
    op: String,
    #[serde(default)]
    args: Value,
    #[serde(default)]
    session_id: String,
}

async fn act_step(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(body): Json<ActBody>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let now = now_secs();
    {
        let mut map = st.sessions.lock().unwrap();
        ServerState::prune_sessions_locked(&mut map, now);
        if !body.session_id.is_empty() {
            let Some(lease) = map.get_mut(&body.session_id) else {
                return (
                    StatusCode::NOT_FOUND,
                    Json(json!({"ok": false, "error": format!("session {} not found or expired", body.session_id)})),
                )
                    .into_response();
            };
            lease.last_seen = now;
        }
        if let Some(raw_prof) = body.args.get("profile").and_then(Value::as_str)
            && !raw_prof.is_empty()
        {
            let canon = st
                .svc
                .resolve_profile_id(raw_prof)
                .unwrap_or_else(|_| raw_prof.to_string());
            if let Some((owner_sid, _)) = map.iter().find(|(_, s)| s.profile_id == canon)
                && owner_sid != &body.session_id
            {
                return (
                    StatusCode::CONFLICT,
                    Json(json!({"ok": false, "error": format!("profile {canon} is leased by another session")})),
                )
                    .into_response();
            }
        }
    }
    let res = mcp::dispatch_tool(&st, &body.op, &body.args).await;
    let trace_entry = json!({
        "ts": now_secs(),
        "op": body.op,
        "ok": res.is_ok(),
    });
    st.push_trace(trace_entry.clone());
    if !body.session_id.is_empty()
        && let Some(lease) = st.sessions.lock().unwrap().get_mut(&body.session_id)
    {
        lease.records.push(trace_entry);
    }
    match res {
        Ok(content) => Json(json!({"ok": true, "content": content})).into_response(),
        Err(e) => (StatusCode::BAD_REQUEST, Json(json!({"ok": false, "error": e}))).into_response(),
    }
}

#[derive(Deserialize)]
struct RunBody {
    #[serde(default)]
    profile: String,
    #[serde(default)]
    steps: Vec<ActBody>,
}

async fn run_steps(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Json(body): Json<RunBody>,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    let mut results = Vec::new();
    for step in body.steps {
        let mut args = step.args;
        if let Some(obj) = args.as_object_mut()
            && !body.profile.is_empty()
            && !obj.contains_key("profile")
        {
            obj.insert("profile".into(), json!(body.profile));
        }
        match mcp::dispatch_tool(&st, &step.op, &args).await {
            Ok(out) => results.push(json!({"op": step.op, "ok": true, "content": out})),
            Err(e) => {
                return (
                    StatusCode::BAD_REQUEST,
                    Json(json!({"ok": false, "failedOp": step.op, "error": e, "results": results})),
                )
                    .into_response();
            }
        }
    }
    Json(json!({"ok": true, "results": results})).into_response()
}

async fn mobile_stream_ws(
    State(st): State<Arc<ServerState>>,
    headers: HeaderMap,
    Path(id): Path<String>,
    ws: WebSocketUpgrade,
) -> Response {
    if !st.verify_auth(&headers) {
        return unauthorized();
    }
    ws.on_upgrade(move |socket| handle_mobile_ws(socket, st, id))
}

async fn handle_mobile_ws(mut socket: WebSocket, st: Arc<ServerState>, device_id: String) {
    let mut rx = st.svc.realtime.subscribe();
    while let Ok(ev) = rx.recv().await {
        if ev.device_id != device_id {
            continue;
        }
        if let Ok(txt) = serde_json::to_string(&ev)
            && socket.send(WsMessage::Text(txt.into())).await.is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use core_service::{CoreService, NewProfile};
    use serde_json::json;
    use storage_core::{Dirs, MemorySecretStore, Store};
    use tempfile::tempdir;

    use crate::ApiServer;

    #[tokio::test]
    async fn rest_and_mcp_streamable_http_roundtrip() {
        let tmp = tempdir().unwrap();
        let dirs = Dirs::new(tmp.path());
        dirs.ensure().unwrap();
        let st = Arc::new(Store::open(dirs.db(), dirs.backups()).unwrap());
        let sec = Arc::new(MemorySecretStore::new());
        let svc = CoreService::new(st, sec, dirs, "2.0.3", None, None);
        svc.create_profile(&NewProfile {
            name: "Demo".into(),
            ..Default::default()
        })
        .unwrap();

        let srv = ApiServer::start(svc, 0, "secret-token", None)
            .await
            .unwrap();
        let base = format!("http://127.0.0.1:{}", srv.port);
        let client = reqwest::Client::new();

        // Unauthorized rejected
        let unauth = client
            .get(format!("{base}/v1/profiles"))
            .send()
            .await
            .unwrap();
        assert_eq!(unauth.status(), 401);

        // Authorized REST
        let ok = client
            .get(format!("{base}/v1/profiles"))
            .bearer_auth("secret-token")
            .send()
            .await
            .unwrap();
        assert_eq!(ok.status(), 200);
        let rows: serde_json::Value = ok.json().await.unwrap();
        assert_eq!(rows.as_array().unwrap().len(), 1);

        // Unknown session heartbeat returns 404 (not fake 200)
        let bad_hb = client
            .post(format!("{base}/v1/sessions/nonexistent/heartbeat"))
            .bearer_auth("secret-token")
            .send()
            .await
            .unwrap();
        assert_eq!(bad_hb.status(), 404);

        // Live token rotation invalidates old token immediately
        srv.state.update_token("rotated-token");
        let stale = client
            .get(format!("{base}/v1/profiles"))
            .bearer_auth("secret-token")
            .send()
            .await
            .unwrap();
        assert_eq!(stale.status(), 401);

        // MCP initialize + tools/list schemas + tools/call
        let init = client
            .post(format!("{base}/mcp"))
            .bearer_auth("rotated-token")
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
            .send()
            .await
            .unwrap();
        assert_eq!(init.status(), 200);
        let sid = init
            .headers()
            .get("mcp-session-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();

        let list = client
            .post(format!("{base}/mcp"))
            .bearer_auth("rotated-token")
            .header("Mcp-Session-Id", &sid)
            .json(&json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}}))
            .send()
            .await
            .unwrap();
        let list_body: serde_json::Value = list.json().await.unwrap();
        let tools = list_body.pointer("/result/tools").unwrap().as_array().unwrap();
        assert!(tools.len() >= 46);
        let nav_tool = tools.iter().find(|t| t["name"] == "navigate").unwrap();
        assert!(nav_tool.pointer("/inputSchema/properties/url").is_some());

        let call = client
            .post(format!("{base}/mcp"))
            .bearer_auth("rotated-token")
            .header("Mcp-Session-Id", sid)
            .json(&json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"list_profiles","arguments":{}}}))
            .send()
            .await
            .unwrap();
        assert_eq!(call.status(), 200);
        let body: serde_json::Value = call.json().await.unwrap();
        assert!(
            body.pointer("/result/content/0/text")
                .unwrap()
                .as_str()
                .unwrap()
                .contains("Demo")
        );
        srv.close();
    }
}
