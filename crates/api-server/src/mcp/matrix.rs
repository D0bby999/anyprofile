// SPDX-License-Identifier: AGPL-3.0-or-later
use super::{ServerState, dispatch_tool_depth, json_result, str_arg};
use futures_util::{StreamExt, stream};
use serde_json::{Value, json};
use std::{collections::HashSet, sync::Arc, time::Instant};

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
        "tap" | "double_tap" | "long_press" => point("x") && point("y"),
        "swipe" => ["x1", "y1", "x2", "y2"].into_iter().all(point),
        "press_key" | "key" => present("key"),
        "tap_text" | "type" => present("text"),
        "launch_app" | "stop_app" => present("package"),
        "open_url" => present("url"),
        "snapshot" | "current_app" => true,
        _ => false,
    }
}

fn prepare(step: &Value) -> Result<(&str, Value), String> {
    let op = step
        .get("op")
        .or_else(|| step.get("action"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let params = step.get("params").unwrap_or(step);
    if !params.is_object() {
        return Err("invalid mobile step parameters".into());
    }
    match op {
        op if op != "device_key"
            && op
                .strip_prefix("device_")
                .is_some_and(|action| valid_action(action, params)) =>
        {
            ()
        }
        "vm_execute_chunk" => {
            let items = params["steps"].as_array().ok_or("expected chunk steps")?;
            if items.is_empty()
                || items.iter().any(|item| match str_arg(item, "op") {
                    "wait" | "sleep" => item.get("ms").is_some_and(|v| !v.is_u64()),
                    op @ ("tap" | "swipe" | "type" | "key" | "press_key") => {
                        !valid_action(op, item)
                    }
                    _ => true,
                })
            {
                return Err("empty or unsupported mobile chunk".into());
            }
        }
        _ => return Err("matrix requires supported mobile steps only".into()),
    }
    Ok((op, params.clone()))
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
    let targets = ids
        .into_iter()
        .map(|id| {
            let generation = realtime.cancel_generation(&id);
            (id, generation)
        })
        .collect::<Vec<_>>();
    let results = stream::iter(targets).map(|(id, generation)| {
        let steps = &prepared;
        async move {
            let start = Instant::now();
            let mut times = Vec::new();
            let mut status = "ok";
            let mut ran = 0;
            for (op, params) in steps {
                if realtime.cancel_generation(&id) != generation { status = "cancelled"; break; }
                if st.svc.avo.adb_for(&id).is_none() || st.svc.store.get_mobile_device(&id).is_err() {
                    status = "unavailable";
                    break;
                }
                let mut params = params.clone();
                params["device"] = json!(id);
                let tick = Instant::now();
                let result = Box::pin(dispatch_tool_depth(st, op, &params, depth+1)).await;
                times.push(tick.elapsed().as_millis());
                if result.is_err() { status = "failed"; break; }
                if realtime.cancel_generation(&id) != generation { status = "cancelled"; break; }
                ran += 1;
                realtime.emit(&id,"skill_progress",json!({"stepsRun":ran,"total":steps.len()}));
            }
            let report = json!({"device":id,"status":status,"stepsRun":ran,"stoppedAt":(status!="ok").then_some(ran+1),"stepMs":times,"elapsedMs":start.elapsed().as_millis()});
            realtime.emit(&id,"skill_finished",report.clone());
            report
        }
    }).buffer_unordered(width).collect::<Vec<_>>().await;
    json_result(&json!({"skill":args["name"],"results":results}))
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
        assert!(prepare(&json!({"op":"device_tap","params":{"x":0,"y":1}})).is_ok());
        assert!(prepare(&json!({"action":"device_current_app"})).is_ok());
    }
}
