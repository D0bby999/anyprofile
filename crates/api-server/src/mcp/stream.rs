// SPDX-License-Identifier: AGPL-3.0-or-later

use std::{convert::Infallible, sync::Arc, time::Duration};

use axum::http::{HeaderMap, header};
use axum::response::{IntoResponse, Response, Sse, sse::Event};
use futures_util::stream;
use serde_json::{Value, json};
use tokio::time::{Instant, sleep};

use super::{JsonRpcReq, ServerState, rpc_reply};

pub(super) fn progress_token(headers: &HeaderMap, req: &JsonRpcReq) -> Option<Value> {
    if req.method != "tools/call" || req.id.is_none() {
        return None;
    }
    let token = req.params.pointer("/_meta/progressToken")?;
    if !token.is_string() && !token.is_i64() && !token.is_u64() {
        return None;
    }
    let accepts_stream = headers
        .get_all(header::ACCEPT)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(','))
        .any(|item| {
            let mut parts = item.split(';');
            parts
                .next()
                .unwrap_or_default()
                .trim()
                .eq_ignore_ascii_case("text/event-stream")
                && parts
                    .filter_map(|p| p.split_once('='))
                    .filter(|(k, _)| k.trim().eq_ignore_ascii_case("q"))
                    .all(|(_, v)| v.trim().parse::<f32>().is_ok_and(|q| q > 0.0 && q <= 1.0))
        });
    accepts_stream.then(|| token.clone())
}

pub(super) fn response(st: Arc<ServerState>, req: JsonRpcReq, token: Value) -> Response {
    let id = req.id.clone();
    let started = Instant::now();
    // A disconnected 2025 MCP client has not cancelled the tool. Keep its existing deadline.
    let task = tokio::spawn(rpc_reply(st, req));
    let events = stream::unfold(Some((task, true)), move |state| {
        let token = token.clone();
        let id = id.clone();
        async move {
            let (mut task, first) = state?;
            if !first {
                tokio::select! {
                    biased;
                    result = &mut task => {
                        let reply = result.unwrap_or_else(|_| json!({
                            "jsonrpc":"2.0", "id":id, "error":{"code":-32603,"message":"Tool task failed"}
                        }));
                        return Some((Ok::<_, Infallible>(Event::default().data(reply.to_string())), None));
                    }
                    _ = sleep(Duration::from_secs(10)) => {}
                }
            }
            let elapsed = started.elapsed().as_secs();
            let progress = json!({"jsonrpc":"2.0", "method":"notifications/progress", "params":{
                "progressToken": token, "progress": elapsed, "message": format!("Tool running ({elapsed}s)")
            }});
            Some((
                Ok(Event::default().data(progress.to_string())),
                Some((task, false)),
            ))
        }
    });
    Sse::new(events).into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_requires_explicit_accept_and_a_progress_token() {
        let mut req = JsonRpcReq {
            id: Some(json!(1)),
            method: "tools/call".into(),
            params: json!({"_meta":{"progressToken":"x"}}),
        };
        let mut h = HeaderMap::new();
        for value in [
            "*/*",
            "application/json",
            "text/event-stream; q=0.0",
            "text/event-stream;q=bad",
        ] {
            h.insert(header::ACCEPT, value.parse().unwrap());
            assert_eq!(progress_token(&h, &req), None);
        }
        h.append(header::ACCEPT, "Text/Event-Stream; q=0.8".parse().unwrap());
        assert_eq!(progress_token(&h, &req), Some(json!("x")));
        for token in [json!(false), json!(1.1), json!({}), Value::Null] {
            req.params["_meta"]["progressToken"] = token;
            assert_eq!(progress_token(&h, &req), None);
        }
    }
}
