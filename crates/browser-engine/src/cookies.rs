// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const MAX_COOKIES: usize = 5000;
pub const MAX_FILE_BYTES: usize = 5 << 20;
const MAX_VALUE: usize = 4096;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Cookie {
    pub name: String,
    pub value: String,
    pub domain: String,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub secure: bool,
    #[serde(default, rename = "httpOnly")]
    pub http_only: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub same_site: String,
    #[serde(default, skip_serializing_if = "is_zero_f64")]
    pub expires: f64,
}

fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JsonCookie {
    #[serde(default)]
    name: String,
    #[serde(default)]
    value: String,
    #[serde(default)]
    domain: String,
    #[serde(default)]
    path: String,
    #[serde(default)]
    secure: bool,
    #[serde(default, rename = "httpOnly")]
    http_only: bool,
    #[serde(default)]
    same_site: String,
    #[serde(default)]
    expiration_date: Option<f64>,
    #[serde(default)]
    expires: Option<f64>,
    #[serde(default)]
    session: bool,
}

#[derive(Deserialize)]
struct CookieWrapper {
    #[serde(default)]
    cookies: Vec<JsonCookie>,
}

pub fn parse(raw: &[u8]) -> Result<(Vec<Cookie>, usize), String> {
    let data = raw.strip_prefix(&[0xef, 0xbb, 0xbf]).unwrap_or(raw);
    let trimmed = trim_ascii(data);
    let all = if trimmed.starts_with(b"[") || trimmed.starts_with(b"{") {
        parse_json(trimmed)?
    } else {
        parse_netscape(data)?
    };
    if all.len() > MAX_COOKIES {
        return Err(format!("more than {MAX_COOKIES} cookies"));
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0);
    let mut out = Vec::new();
    let mut skipped = 0usize;
    for mut c in all {
        if c.name.is_empty()
            || c.domain.is_empty()
            || c.value.len() > MAX_VALUE
            || (c.expires > 0.0 && c.expires < now)
        {
            skipped += 1;
            continue;
        }
        if c.path.is_empty() {
            c.path = "/".to_string();
        }
        out.push(c);
    }
    if out.is_empty() && skipped == 0 {
        return Err("no cookies found".into());
    }
    Ok((out, skipped))
}

fn trim_ascii(mut b: &[u8]) -> &[u8] {
    while let Some(&first) = b.first() {
        if first.is_ascii_whitespace() {
            b = &b[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = b.last() {
        if last.is_ascii_whitespace() {
            b = &b[..b.len() - 1];
        } else {
            break;
        }
    }
    b
}

fn parse_json(b: &[u8]) -> Result<Vec<Cookie>, String> {
    let list: Vec<JsonCookie> = if b.starts_with(b"{") {
        let wrap: CookieWrapper =
            serde_json::from_slice(b).map_err(|e| format!("not valid JSON: {e}"))?;
        wrap.cookies
    } else {
        serde_json::from_slice(b).map_err(|e| format!("not valid JSON: {e}"))?
    };
    let mut out = Vec::with_capacity(list.len());
    for j in list {
        let expires = if j.session {
            0.0
        } else if let Some(ed) = j.expiration_date {
            ed
        } else if let Some(ex) = j.expires
            && ex > 0.0
        {
            ex
        } else {
            0.0
        };
        out.push(Cookie {
            name: j.name,
            value: j.value,
            domain: j.domain,
            path: j.path,
            secure: j.secure,
            http_only: j.http_only,
            same_site: normalize_same_site(&j.same_site),
            expires,
        });
    }
    Ok(out)
}

fn normalize_same_site(v: &str) -> String {
    match v.to_ascii_lowercase().as_str() {
        "no_restriction" | "none" => "None".to_string(),
        "lax" => "Lax".to_string(),
        "strict" => "Strict".to_string(),
        _ => String::new(),
    }
}

fn parse_netscape(data: &[u8]) -> Result<Vec<Cookie>, String> {
    let text = String::from_utf8_lossy(data);
    let mut out = Vec::new();
    for raw_line in text.lines() {
        let mut line = raw_line.trim_end_matches('\r');
        let http_only = if let Some(rest) = line.strip_prefix("#HttpOnly_") {
            line = rest;
            true
        } else if line.starts_with('#') || line.trim().is_empty() {
            continue;
        } else {
            false
        };
        let fields: Vec<&str> = line.split('\t').collect();
        if fields.len() != 7 {
            continue;
        }
        let Ok(exp) = fields[4].parse::<f64>() else {
            continue;
        };
        if exp.is_nan() {
            continue;
        }
        out.push(Cookie {
            domain: fields[0].to_string(),
            path: fields[2].to_string(),
            secure: fields[3].eq_ignore_ascii_case("TRUE"),
            expires: exp,
            name: fields[5].to_string(),
            value: fields[6].to_string(),
            http_only,
            same_site: String::new(),
        });
    }
    if out.is_empty() {
        return Err("no valid cookies.txt line found".into());
    }
    Ok(out)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ExportedCookie<'a> {
    domain: &'a str,
    name: &'a str,
    value: &'a str,
    path: &'a str,
    secure: bool,
    #[serde(rename = "httpOnly")]
    http_only: bool,
    same_site: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    expiration_date: Option<f64>,
    host_only: bool,
    session: bool,
}

pub fn export_json(cs: &[Cookie]) -> Result<Vec<u8>, String> {
    let out: Vec<ExportedCookie<'_>> = cs
        .iter()
        .map(|c| {
            let ss = match c.same_site.as_str() {
                "None" => "no_restriction".to_string(),
                "" => "unspecified".to_string(),
                other => other.to_ascii_lowercase(),
            };
            ExportedCookie {
                domain: &c.domain,
                name: &c.name,
                value: &c.value,
                path: &c.path,
                secure: c.secure,
                http_only: c.http_only,
                same_site: ss,
                expiration_date: (c.expires > 0.0).then_some(c.expires),
                host_only: !c.domain.starts_with('.'),
                session: c.expires <= 0.0,
            }
        })
        .collect();
    serde_json::to_vec_pretty(&out).map_err(|e| e.to_string())
}

pub fn export_netscape(cs: &[Cookie]) -> Vec<u8> {
    let mut sb = String::from("# Netscape HTTP Cookie File\n");
    for c in cs {
        if c.name.is_empty() || c.domain.is_empty() {
            continue;
        }
        let path = if c.path.is_empty() { "/" } else { &c.path };
        if [c.domain.as_str(), path, c.name.as_str(), c.value.as_str()]
            .iter()
            .any(|s| s.contains(['\r', '\n', '\t']))
        {
            continue;
        }
        let prefix = if c.http_only { "#HttpOnly_" } else { "" };
        let sub = if c.domain.starts_with('.') {
            "TRUE"
        } else {
            "FALSE"
        };
        let sec = if c.secure { "TRUE" } else { "FALSE" };
        let exp = if c.expires > 0.0 && c.expires.is_finite() {
            c.expires as i64
        } else {
            0
        };
        sb.push_str(&format!(
            "{prefix}{}\t{sub}\t{path}\t{sec}\t{exp}\t{}\t{}\n",
            c.domain, c.name, c.value
        ));
    }
    sb.into_bytes()
}

pub fn top_domains(cs: &[Cookie], n: usize) -> Vec<String> {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for c in cs {
        let low = c.domain.to_ascii_lowercase();
        let d = low
            .strip_prefix('.')
            .unwrap_or(&low)
            .strip_prefix("www.")
            .unwrap_or_else(|| low.strip_prefix('.').unwrap_or(&low));
        *counts.entry(d.to_string()).or_default() += 1;
    }
    let mut out: Vec<(String, usize)> = counts.into_iter().collect();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    out.into_iter().take(n).map(|(d, _)| d).collect()
}
