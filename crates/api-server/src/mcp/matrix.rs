// SPDX-License-Identifier: AGPL-3.0-or-later
use super::{ServerState, dispatch_tool_depth, json_result, str_arg};
use futures_util::{StreamExt, stream};
use mobile_engine::realtime::{EvidenceItem, EvidenceRun, MAX_LOGCAT_BYTES, truncate_tail_utf8};
use serde_json::{Value, json};
use std::{
    collections::HashSet,
    sync::Arc,
    time::{Duration, Instant},
};

fn targets(args: &Value) -> Result<(Vec<String>, usize), String> {
    let ids: Vec<String> = serde_json::from_value(args["devices"].clone())
        .map_err(|_| "devices must contain device IDs")?;
    let width = args
        .get("parallelism")
        .map_or(Some(2), Value::as_u64)
        .filter(|n| (1..=8).contains(n))
        .ok_or("parallelism must be 1..8")?;
    let mut seen = HashSet::new();
    if !(1..=64).contains(&ids.len())
        || ids
            .iter()
            .any(|id| id.trim().is_empty() || id != id.trim() || !seen.insert(id))
    {
        return Err("supply 1..64 unique device IDs".into());
    }
    Ok((ids, width as usize))
}

fn valid_action(op: &str, args: &Value) -> bool {
    let point = |key: &str| args[key].as_u64().is_some_and(|v| v <= i32::MAX as u64);
    let present = |key: &str| !str_arg(args, key).is_empty();
    match op {
        "tap" | "double_tap" | "long_press" => {
            (point("x") && point("y")) || args.get("selector").is_some_and(Value::is_object)
        }
        "swipe" => ["x1", "y1", "x2", "y2"].into_iter().all(point),
        "press_key" | "key" => present("key"),
        "tap_text" | "type" => present("text"),
        "launch_app" | "stop_app" => present("package"),
        "open_url" => present("url"),
        "tap_and_observe" | "scroll_until" | "snapshot" | "current_app" => true,
        _ => false,
    }
}

pub(super) fn chunk_steps(params: &Value) -> Result<&[Value], String> {
    let items = params["steps"].as_array().ok_or("expected chunk steps")?;
    if items.is_empty()
        || items.iter().any(|item| match str_arg(item, "op") {
            "wait" | "sleep" => item.get("ms").is_some_and(|v| !v.is_u64()),
            "tap" => item.get("selector").is_some() || !valid_action("tap", item),
            op @ ("swipe" | "type" | "key" | "press_key") => !valid_action(op, item),
            _ => true,
        })
    {
        return Err("empty or unsupported mobile chunk".into());
    }
    Ok(items)
}

struct PreparedStep<'a> {
    op: &'a str,
    params: Value,
    only: Option<HashSet<String>>,
}

fn is_mutating_op(op: &str) -> bool {
    !matches!(op, "device_snapshot" | "device_current_app")
}

fn prepare(step: &Value) -> Result<PreparedStep<'_>, String> {
    let op = step
        .get("op")
        .or_else(|| step.get("action"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = step.get("params").unwrap_or(step);
    if !params.is_object() {
        return Err("invalid mobile step parameters".into());
    }
    let only = if let Some(arr) = step.get("only").and_then(Value::as_array) {
        let mut set = HashSet::new();
        for item in arr {
            let s = item.as_str().ok_or("step 'only' must contain device IDs")?;
            set.insert(s.to_string());
        }
        Some(set)
    } else {
        None
    };
    match op {
        op if op != "device_key"
            && op
                .strip_prefix("device_")
                .is_some_and(|action| valid_action(action, params)) => {}
        "vm_execute_chunk" => {
            chunk_steps(params)?;
        }
        _ => return Err("matrix requires supported mobile steps only".into()),
    }
    Ok(PreparedStep {
        op,
        params: params.clone(),
        only,
    })
}

async fn capture_failure_evidence(st: &Arc<ServerState>, device_id: &str) -> (String, String) {
    let shot = st
        .svc
        .mobile_thumbnail(device_id, String::new())
        .await
        .map(|(_, data)| data)
        .unwrap_or_default();
    let logcat = if let Some(adb) = st.svc.avo.adb_for(device_id) {
        adb.shell("logcat -d -t 60", Duration::from_secs(4))
            .await
            .map(|s| truncate_tail_utf8(&s, MAX_LOGCAT_BYTES))
            .unwrap_or_default()
    } else {
        String::new()
    };
    (shot, logcat)
}

pub(super) async fn run(
    st: &Arc<ServerState>,
    args: &Value,
    steps: &[Value],
    depth: u8,
) -> Result<Vec<Value>, String> {
    let (ids, width) = targets(args)?;
    if steps.is_empty() || depth >= 3 {
        return Err("empty or deeply nested matrix".into());
    }
    let prepared = steps.iter().map(prepare).collect::<Result<Vec<_>, _>>()?;
    let realtime = &st.svc.realtime;
    let skill_name = args["name"].as_str().unwrap_or("matrix").to_string();
    let targets = ids
        .into_iter()
        .enumerate()
        .map(|(idx, id)| {
            let generation = realtime.cancel_generation(&id);
            (idx, id, generation)
        })
        .collect::<Vec<_>>();
    let mut indexed = stream::iter(targets)
        .map(|(idx, id, generation)| {
            let steps = &prepared;
            async move {
                let start = Instant::now();
                let mut times = Vec::new();
                let mut status = "ok";
                let mut ran = 0usize;
                let mut err_msg = String::new();
                let mut err_code = String::new();
                let dev_name = st
                    .svc
                    .store
                    .get_mobile_device(&id)
                    .map(|d| d.name)
                    .unwrap_or_else(|_| id.clone());
                for step in steps {
                    if let Some(only) = &step.only
                        && !only.contains(&id)
                    {
                        continue;
                    }
                    if realtime.cancel_generation(&id) != generation {
                        status = "cancelled";
                        err_code = "CANCELLED".into();
                        break;
                    }
                    if st.svc.avo.adb_for(&id).is_none()
                        || st.svc.store.get_mobile_device(&id).is_err()
                    {
                        status = "unavailable";
                        err_code = "DEVICE_OFFLINE".into();
                        break;
                    }
                    if is_mutating_op(step.op) && realtime.is_manual_control(&id) {
                        status = "blocked";
                        err_code = "MANUAL_CONTROL".into();
                        err_msg = "device is held under human takeover".into();
                        realtime.emit(
                            &id,
                            "agent_blocked",
                            json!({"op": step.op, "reason": "manual_control"}),
                        );
                        break;
                    }
                    let mut params = step.params.clone();
                    params["device"] = json!(id);
                    let tick = Instant::now();
                    let result =
                        Box::pin(dispatch_tool_depth(st, step.op, &params, depth + 1)).await;
                    times.push(tick.elapsed().as_millis());
                    if let Err(e) = result {
                        status = "failed";
                        err_code = "EXECUTION_FAILED".into();
                        err_msg = if step.op == "device_type" {
                            "type action failed (input redacted)".into()
                        } else {
                            e
                        };
                        break;
                    }
                    if realtime.cancel_generation(&id) != generation {
                        status = "cancelled";
                        err_code = "CANCELLED".into();
                        break;
                    }
                    ran += 1;
                    realtime.emit(
                        &id,
                        "skill_progress",
                        json!({"stepsRun": ran, "total": steps.len()}),
                    );
                }
                let elapsed_ms = start.elapsed().as_millis() as u64;
                let (shot, logcat) = if status == "failed" {
                    capture_failure_evidence(st, &id).await
                } else {
                    (String::new(), String::new())
                };
                let evidence = EvidenceItem {
                    device_id: id.clone(),
                    device_name: dev_name,
                    status: status.to_string(),
                    error_code: err_code.clone(),
                    error: err_msg.clone(),
                    screenshot: shot,
                    logcat,
                    steps_run: ran,
                    elapsed_ms,
                };
                let mut report = json!({
                    "device": id,
                    "status": status,
                    "stepsRun": ran,
                    "stoppedAt": (status != "ok").then_some(ran + 1),
                    "stepMs": times,
                    "elapsedMs": elapsed_ms,
                });
                if !err_code.is_empty() {
                    report["errorCode"] = json!(err_code);
                }
                if !err_msg.is_empty() {
                    report["error"] = json!(err_msg);
                }
                realtime.emit(&id, "skill_finished", report.clone());
                (idx, report, evidence)
            }
        })
        .buffer_unordered(width)
        .collect::<Vec<_>>()
        .await;
    indexed.sort_by_key(|(idx, _, _)| *idx);
    let mut results = Vec::with_capacity(indexed.len());
    let mut items = Vec::with_capacity(indexed.len());
    for (_, report, ev) in indexed {
        results.push(report);
        items.push(ev);
    }
    let run_record = realtime.record_evidence_run(EvidenceRun {
        id: String::new(),
        name: skill_name.clone(),
        started_at_ms: 0,
        items,
    });
    json_result(&json!({
        "runId": run_record.id,
        "skill": skill_name,
        "results": results,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_duplicate_devices_and_out_of_range_limits() {
        for devices in [json!([]), json!(["d1", "d1"]), json!([" "]), json!(null)] {
            assert!(targets(&json!({"devices":devices})).is_err());
        }
        assert!(targets(&json!({"devices":["a"],"parallelism":9})).is_err());
        assert_eq!(targets(&json!({"devices":["a","b"]})).unwrap().1, 2);
    }
    #[test]
    fn only_dispatches_device_scoped_actions() {
        for op in [
            "anyprofile",
            "hivemind_run_skill",
            "device_clear_app",
            "apk_tap",
            "flow_run",
        ] {
            assert!(prepare(&json!({"op":op})).is_err());
        }
        assert!(prepare(&json!({"op":"vm_execute_chunk","steps":[{"op":"bad"}]})).is_err());
        assert!(prepare(&json!({"op":"device_tap","x":0})).is_err());
        let chunk = json!({"op":"vm_execute_chunk","steps":[{"op":"tap","selector":{"text":"OK"}}]});
        assert!(prepare(&chunk).is_err());
        assert!(prepare(&json!({"op":"device_tap","params":{"x":0,"y":1}})).is_ok());
        assert!(prepare(&json!({"op":"device_tap","params":{"selector":{"text":"OK"}}})).is_ok());
        let step = json!({"action":"device_current_app","only":["d1"]});
        let p = prepare(&step).unwrap();
        assert!(p.only.unwrap().contains("d1"));
    }
}
