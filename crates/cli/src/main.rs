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

fn parse_args(args: &[String]) -> Value {
    if args.len() == 1 && args[0].trim_start().starts_with('{')
        && let Ok(v) = serde_json::from_str::<Value>(&args[0])
    {
        return v;
    }
    let mut map = Map::new();
    for arg in args {
        if let Some((k, v)) = arg.split_once('=') {
            let parsed = if v == "true" {
                Value::Bool(true)
            } else if v == "false" {
                Value::Bool(false)
            } else if let Ok(n) = v.parse::<i64>() {
                Value::Number(n.into())
            } else if let Ok(f) = v.parse::<f64>()
                && let Some(num) = serde_json::Number::from_f64(f)
            {
                Value::Number(num)
            } else {
                Value::String(v.to_string())
            };
            map.insert(k.to_string(), parsed);
        }
    }
    Value::Object(map)
}

fn session_file() -> PathBuf {
    env::temp_dir().join("anyprofile-cli.sid")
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
            }
        }
    } else {
        println!("{}", serde_json::to_string_pretty(&body).unwrap_or_default());
    }
    if body.pointer("/result/isError").and_then(Value::as_bool) == Some(true) || !status.is_success()
    {
        process::exit(1);
    }
}
