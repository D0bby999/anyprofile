// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::Path;
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value, json};
use url::Url;
use uuid::Uuid;

pub const MAX_FILE_BYTES: usize = 5 << 20;
const MAX_ITEMS: usize = 10_000;

#[derive(Debug, Clone, Default)]
pub struct Node {
    pub name: String,
    pub url: String,
    pub children: Vec<Node>,
}

fn token_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r#"(?is)<h3[^>]*>(.*?)</h3>|<a\s[^>]*?href\s*=\s*"([^"]*)"[^>]*>(.*?)</a>|<dl[^>]*>|</dl>"#)
            .unwrap()
    })
}

fn tag_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"<[^>]*>").unwrap())
}

fn unescape_html(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&apos;", "'")
}

fn clean(s: &str) -> String {
    let stripped = tag_re().replace_all(s, "");
    let unescaped = unescape_html(&stripped);
    let trimmed = unescaped.trim();
    trimmed.chars().take(500).collect()
}

pub fn parse(raw: &[u8]) -> Result<(Node, usize), String> {
    let text = String::from_utf8_lossy(raw);
    let mut stack: Vec<Node> = vec![Node::default()];
    let mut pending: Option<Node> = None;
    let mut count = 0usize;

    for cap in token_re().captures_iter(&text) {
        let m0 = cap.get(0).unwrap().as_str();
        let tok: String = m0.chars().take(4).collect::<String>().to_ascii_lowercase();
        if tok.starts_with("<h3") {
            if let Some(p) = pending.take() {
                stack.last_mut().unwrap().children.push(p);
            }
            let title = cap.get(1).map(|m| clean(m.as_str())).unwrap_or_default();
            pending = Some(Node {
                name: title,
                url: String::new(),
                children: Vec::new(),
            });
        } else if tok.starts_with("<a") {
            if let Some(p) = pending.take() {
                stack.last_mut().unwrap().children.push(p);
            }
            let href = unescape_html(cap.get(2).map(|m| m.as_str()).unwrap_or_default());
            let Ok(parsed) = Url::parse(&href) else {
                continue;
            };
            if parsed.scheme() != "http" && parsed.scheme() != "https" {
                continue;
            }
            count += 1;
            if count > MAX_ITEMS {
                return Err(format!("more than {MAX_ITEMS} bookmarks"));
            }
            let mut name = cap.get(3).map(|m| clean(m.as_str())).unwrap_or_default();
            if name.is_empty() {
                name = href.clone();
            }
            stack.last_mut().unwrap().children.push(Node {
                name,
                url: href,
                children: Vec::new(),
            });
        } else if tok.starts_with("</dl") {
            if let Some(p) = pending.take() {
                stack.last_mut().unwrap().children.push(p);
            }
            if stack.len() > 1 {
                let done = stack.pop().unwrap();
                stack.last_mut().unwrap().children.push(done);
            }
        } else if let Some(p) = pending.take() {
            stack.push(p);
        }
    }
    if let Some(p) = pending.take() {
        stack.last_mut().unwrap().children.push(p);
    }
    while stack.len() > 1 {
        let done = stack.pop().unwrap();
        stack.last_mut().unwrap().children.push(done);
    }
    if count == 0 {
        return Err("no http or https bookmarks in the file".into());
    }
    Ok((stack.pop().unwrap(), count))
}

pub fn add_to_profile(udd: &Path, folder: &str, root: &Node) -> Result<(), String> {
    let path = udd.join("Default").join("Bookmarks");
    let mut doc: Value = match fs::read(&path) {
        Ok(b) => serde_json::from_slice(&b).map_err(|e| format!("read {}: {e}", path.display()))?,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => empty_doc(),
        Err(e) => return Err(e.to_string()),
    };

    let mut next_id = max_id(&doc) + 1;
    let now = webkit_now().to_string();
    let wrapped = Node {
        name: folder.to_string(),
        url: String::new(),
        children: root.children.clone(),
    };
    let entry = to_json(&wrapped, &mut next_id, &now);

    let bar = doc
        .get_mut("roots")
        .and_then(|r| r.get_mut("bookmark_bar"))
        .and_then(|b| b.as_object_mut())
        .ok_or_else(|| "the profile's Bookmarks file has no bookmarks bar".to_string())?;
    let kids = bar
        .entry("children")
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(arr) = kids.as_array_mut() {
        arr.push(entry);
    }
    if let Some(obj) = doc.as_object_mut() {
        obj.remove("checksum");
    }

    let out = serde_json::to_vec_pretty(&doc).map_err(|e| e.to_string())?;
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let tmp = path.with_extension("anyprofile-tmp");
    fs::write(&tmp, out).map_err(|e| e.to_string())?;
    fs::rename(&tmp, &path).map_err(|e| e.to_string())
}

fn to_json(n: &Node, next: &mut i64, now: &str) -> Value {
    let id = next.to_string();
    *next += 1;
    let mut m = Map::new();
    m.insert("id".into(), Value::String(id));
    m.insert("guid".into(), Value::String(Uuid::new_v4().to_string()));
    m.insert("name".into(), Value::String(n.name.clone()));
    m.insert("date_added".into(), Value::String(now.to_string()));
    if !n.url.is_empty() {
        m.insert("type".into(), Value::String("url".into()));
        m.insert("url".into(), Value::String(n.url.clone()));
        return Value::Object(m);
    }
    let kids: Vec<Value> = n.children.iter().map(|c| to_json(c, next, now)).collect();
    m.insert("type".into(), Value::String("folder".into()));
    m.insert("children".into(), Value::Array(kids));
    m.insert("date_modified".into(), Value::String(now.to_string()));
    Value::Object(m)
}

fn empty_doc() -> Value {
    let folder = |id: &str, name: &str, guid: &str| {
        json!({
            "id": id,
            "guid": guid,
            "name": name,
            "type": "folder",
            "children": [],
            "date_added": "0",
            "date_modified": "0",
        })
    };
    json!({
        "version": 1,
        "roots": {
            "bookmark_bar": folder("1", "Bookmarks bar", "0bc5d13f-2cba-5d74-951f-3f233fe6c908"),
            "other": folder("2", "Other bookmarks", "82b081ec-3dd3-529c-8475-ab6c344590dd"),
            "synced": folder("3", "Mobile bookmarks", "4cf2e351-0e85-532b-bb37-df045d8f8d0f"),
        }
    })
}

fn max_id(v: &Value) -> i64 {
    let mut best = 0i64;
    match v {
        Value::Object(map) => {
            if let Some(s) = map.get("id").and_then(Value::as_str)
                && let Ok(n) = s.parse::<i64>()
            {
                best = best.max(n);
            }
            for child in map.values() {
                best = best.max(max_id(child));
            }
        }
        Value::Array(arr) => {
            for child in arr {
                best = best.max(max_id(child));
            }
        }
        _ => {}
    }
    best
}

fn webkit_now() -> i64 {
    let micros = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_micros() as i64)
        .unwrap_or(0);
    micros + 11_644_473_600 * 1_000_000
}
