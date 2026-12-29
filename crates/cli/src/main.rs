// SPDX-License-Identifier: AGPL-3.0-or-later

//! Command-line client for AnyProfile's Streamable HTTP MCP server.

use std::env;
use std::fs;
use std::path::PathBuf;
use std::process;

use serde_json::{Map, Value, json};

fn load_config() -> Result<(String, String), String> {
    let url = env::var("ANYPROFILE_URL").unwrap_or_default().trim().to_string();
    let tok = env::var("ANYPROFILE_TOKEN").unwrap_or_default().trim().to_string();
    if !url.is_empty() && !tok.is_empty() {
        let auth = if tok.starts_with("Bearer ") {
            tok
        } else {
            format!("Bearer {tok}")
        };
        return Ok((url, auth));
    }

    let home = dirs::home_dir().ok_or("cannot determine home directory")?;
    let candidates = [
        home.join(".gemini/antigravity/mcp_config.json"),
        home.join(".gemini/config/mcp_config.json"),
        home.join(".cursor/mcp.json"),
        home.join(".claude.json"),
    ];
    for p in candidates {
        let Ok(raw) = fs::read_to_string(&p) else {
            continue;
        };
        let Ok(v) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if let Some(ap) = v.pointer("/mcpServers/anyprofile") {
            let u = ap
                .get("serverUrl")
                .or_else(|| ap.get("url"))
                .and_then(Value::as_str)
                .unwrap_or_default();
            let auth = ap
                .pointer("/headers/Authorization")
                .and_then(Value::as_str)
                .unwrap_or_default();
            if !u.is_empty() && !auth.is_empty() {
                return Ok((u.to_string(), auth.to_string()));
            }
        }
    }
    Err("set ANYPROFILE_URL and ANYPROFILE_TOKEN or configure mcpServers.anyprofile".into())
}

fn is_numeric_key(k: &str) -> bool {
    matches!(
        k,
        "x" | "y"
            | "x1"
            | "y1"
            | "x2"
            | "y2"
            | "from_x"
            | "from_y"
            | "to_x"
            | "to_y"
            | "dx"
            | "dy"
            | "amount"
            | "duration_ms"
            | "timeout_ms"
            | "timeout_seconds"
            | "ms"
            | "port"
            | "limit"
            | "offset"
            | "max_chars"
            | "lines"
            | "count"
            | "ram_mb"
            | "cpus"
    )
}

fn is_bool_key(k: &str) -> bool {
    matches!(
        k,
        "open"
            | "wait"
            | "headless"
            | "exact"
            | "clear"
            | "submit"
            | "audio_only"
            | "playlist"
            | "with_gms"
            | "auto_proxy"
            | "stop_host"
            | "clear_data"
    )
}

fn parse_args(args: &[String]) -> Value {
    if args.len() == 1
        && args[0].trim_start().starts_with('{')
        && let Ok(v) = serde_json::from_str::<Value>(&args[0])
    {
        return v;
    }
    let mut map = Map::new();
    for arg in args {
        if let Some((k, v)) = arg.split_once('=') {
            // Preserve string values like OTP codes ("001234") unless the key is explicitly numeric/boolean.
            let parsed = if is_bool_key(k) && (v == "true" || v == "false") {
                Value::Bool(v == "true")
            } else if is_numeric_key(k) {
                if let Ok(n) = v.parse::<i64>() {
                    Value::Number(n.into())
                } else if let Ok(f) = v.parse::<f64>()
                    && let Some(num) = serde_json::Number::from_f64(f)
                {
                    Value::Number(num)
                } else {
                    Value::String(v.to_string())
                }
            } else {
                Value::String(v.to_string())
            };
            map.insert(k.to_string(), parsed);
        }
    }
    Value::Object(map)
}

fn session_file() -> PathBuf {
    let dir = dirs::cache_dir()
        .unwrap_or_else(env::temp_dir)
        .join("anyprofile-cli");
    let _ = fs::create_dir_all(&dir);
    dir.join("session.sid")
}

#[tokio::main]
async fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "-h" | "--help") {
        eprintln!("Usage: anyprofile-cli <tool|tools> [key=value ... | '{{json}}']");
        process::exit(0);
    }

    let (url, auth) = match load_config() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("error: {e}");
            process::exit(1);
        }
    };

    let client = reqwest::Client::new();
    let mut sid = fs::read_to_string(session_file())
        .map(|s| s.trim().to_string())
        .unwrap_or_default();

    if sid.is_empty() {
        let init_res = client
            .post(&url)
            .header("Authorization", &auth)
            .json(&json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}))
            .send()
            .await;
        match init_res {
            Ok(resp) => {
                if let Some(h) = resp.headers().get("mcp-session-id").and_then(|v| v.to_str().ok()) {
                    sid = h.to_string();
                    let _ = fs::write(session_file(), &sid);
                }
            }
            Err(e) => {
                eprintln!("connect error: {e}");
                process::exit(1);
            }
        }
    }

    let payload = if args[0] == "tools" {
        json!({"jsonrpc":"2.0","id":2,"method":"tools/list","params":{}})
    } else {
        let tool_args = parse_args(&args[1..]);
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "tools/call",
            "params": {
                "name": args[0],
                "arguments": tool_args
            }
        })
    };

    let mut req = client
        .post(&url)
        .header("Authorization", &auth)
        .json(&payload);
    if !sid.is_empty() {
        req = req.header("Mcp-Session-Id", &sid);
    }
    let resp = match req.send().await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("request failed: {e}");
            process::exit(1);
        }
    };
    let status = resp.status();
    let body: Value = match resp.json().await {
        Ok(v) => v,
        Err(e) => {
            eprintln!("invalid JSON response ({status}): {e}");
            process::exit(1);
        }
    };
    if let Some(arr) = body.pointer("/result/content").and_then(Value::as_array) {
        for item in arr {
            if let Some(t) = item.get("text").and_then(Value::as_str) {
                println!("{t}");
            } else if item.get("type").and_then(Value::as_str) == Some("image")
                && let Some(data) = item.get("data").and_then(Value::as_str)
            {
                let mime = item
                    .get("mimeType")
                    .and_then(Value::as_str)
                    .unwrap_or("image/png");
                println!("data:{mime};base64,{data}");
            }
        }
    } else {
        println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
    }
    let rpc_err = body.get("error").is_some();
    if rpc_err
        || body.pointer("/result/isError").and_then(Value::as_bool) == Some(true)
        || !status.is_success()
    {
        process::exit(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_numeric_boolean_and_string_args_accurately() {
        let args: Vec<String> = [
            "from_x=10",
            "to_y=250.5",
            "amount=400",
            "max_chars=8000",
            "timeout_ms=5000",
            "lines=50",
            "exact=true",
            "clear=true",
            "submit=false",
            "audio_only=true",
            "playlist=false",
            "text=001234",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
        let v = parse_args(&args);
        assert_eq!(v["from_x"], json!(10));
        assert_eq!(v["to_y"], json!(250.5));
        assert_eq!(v["amount"], json!(400));
        assert_eq!(v["max_chars"], json!(8000));
        assert_eq!(v["timeout_ms"], json!(5000));
        assert_eq!(v["lines"], json!(50));
        assert_eq!(v["exact"], json!(true));
        assert_eq!(v["clear"], json!(true));
        assert_eq!(v["submit"], json!(false));
        assert_eq!(v["audio_only"], json!(true));
        assert_eq!(v["playlist"], json!(false));
        assert_eq!(v["text"], json!("001234"));
    }
}
