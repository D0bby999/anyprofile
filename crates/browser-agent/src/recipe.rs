// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::OnceLock;

use regex::Regex;
use serde::{Deserialize, Serialize};
use storage_core::AppError;

const MAX_SIZE: u64 = 256 << 10;

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Arg {
    pub name: String,
    pub description: String,
    pub required: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct Recipe {
    pub name: String,
    pub description: String,
    pub version: String,
    pub args: Vec<Arg>,
    pub body: String,
    pub file: String,
    pub pro: bool,
}

fn name_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z0-9][a-z0-9-]{0,62}$").unwrap())
}

fn arg_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-z][a-z0-9_]{0,30}$").unwrap())
}

fn hole_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\{\{\s*([a-z][a-z0-9_]*)\s*\}\}").unwrap())
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if (t.starts_with('"') && t.ends_with('"') && t.len() >= 2)
        || (t.starts_with('\'') && t.ends_with('\'') && t.len() >= 2)
    {
        t[1..t.len() - 1].to_string()
    } else {
        t.to_string()
    }
}

pub fn parse(file: &str, data: &[u8]) -> Result<Recipe, AppError> {
    let bad = |msg: String| AppError::new("recipe_invalid", format!("{file}: {msg}"));
    let text = String::from_utf8_lossy(data).replace("\r\n", "\n");
    let Some(rest) = text.strip_prefix("---\n") else {
        return Err(bad("starts without front matter (---)".into()));
    };
    let Some((head, body)) = rest.split_once("\n---\n") else {
        return Err(bad("front matter is not closed with ---".into()));
    };

    let mut r = Recipe {
        file: file.to_string(),
        ..Default::default()
    };
    let mut in_args = false;
    let mut cur_arg: Option<Arg> = None;

    for raw_line in head.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let is_indented = raw_line.starts_with(' ') || raw_line.starts_with('\t');
        if !is_indented {
            if let Some(a) = cur_arg.take() {
                r.args.push(a);
            }
            in_args = false;
            if let Some((k, v)) = trimmed.split_once(':') {
                match k.trim() {
                    "name" => r.name = unquote(v),
                    "description" => r.description = unquote(v),
                    "version" => r.version = unquote(v),
                    "arguments" => in_args = true,
                    _ => {}
                }
            }
        } else if in_args {
            let line = trimmed;
            if let Some(after) = line.strip_prefix('-') {
                if let Some(a) = cur_arg.take() {
                    r.args.push(a);
                }
                let mut a = Arg::default();
                let rest_kv = after.trim();
                if let Some((k, v)) = rest_kv.split_once(':') {
                    apply_arg_field(&mut a, k.trim(), v);
                }
                cur_arg = Some(a);
            } else if let Some(ref mut a) = cur_arg
                && let Some((k, v)) = line.split_once(':')
            {
                apply_arg_field(a, k.trim(), v);
            }
        }
    }
    if let Some(a) = cur_arg.take() {
        r.args.push(a);
    }

    if !name_re().is_match(&r.name) {
        return Err(bad(format!(
            "name {:?} must be lowercase letters, digits and -",
            r.name
        )));
    }
    if r.description.trim().is_empty() {
        return Err(bad("description is missing".into()));
    }
    let mut seen = HashSet::new();
    for a in &r.args {
        if !arg_re().is_match(&a.name) || !seen.insert(a.name.clone()) {
            return Err(bad(format!(
                "argument {:?} must be unique, lowercase letters, digits and _",
                a.name
            )));
        }
    }
    for cap in hole_re().captures_iter(body) {
        let hole = &cap[1];
        if !seen.contains(hole) {
            return Err(bad(format!("{{{{{hole}}}}} is not one of its arguments")));
        }
    }
    r.body = body.trim().to_string();
    Ok(r)
}

fn apply_arg_field(a: &mut Arg, k: &str, v: &str) {
    match k {
        "name" => a.name = unquote(v),
        "description" => a.description = unquote(v),
        "required" => a.required = unquote(v).eq_ignore_ascii_case("true"),
        _ => {}
    }
}

pub fn load(dir: &Path) -> (Vec<Recipe>, Vec<String>) {
    let mut out = Vec::new();
    let mut errs = Vec::new();
    let Ok(entries) = fs::read_dir(dir) else {
        return (out, errs);
    };
    let mut seen: HashMap<String, String> = HashMap::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("md") {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        if !meta.is_file() {
            continue;
        }
        let fname = entry.file_name().to_string_lossy().into_owned();
        if meta.len() > MAX_SIZE {
            errs.push(format!("{fname}: larger than 256 KB"));
            continue;
        }
        let Ok(data) = fs::read(&path) else { continue };
        match parse(&fname, &data) {
            Ok(r) => {
                if let Some(other) = seen.get(&r.name) {
                    errs.push(format!("{fname}: name {:?} is already used by {other}", r.name));
                    continue;
                }
                seen.insert(r.name.clone(), fname);
                out.push(r);
            }
            Err(e) => errs.push(e.to_string()),
        }
    }
    out.sort_by(|a, b| a.name.cmp(&b.name));
    (out, errs)
}

impl Recipe {
    pub fn render(&self, args: &HashMap<String, String>) -> Result<String, AppError> {
        for a in &self.args {
            if a.required
                && args
                    .get(&a.name)
                    .map(|s| s.trim().is_empty())
                    .unwrap_or(true)
            {
                return Err(AppError::new(
                    "recipe_argument",
                    format!("recipe {} needs {}: {}", self.name, a.name, a.description),
                ));
            }
        }
        let rendered = hole_re().replace_all(&self.body, |caps: &regex::Captures<'_>| {
            let name = &caps[1];
            match args.get(name).map(|s| s.trim()) {
                Some(v) if !v.is_empty() => v.to_string(),
                _ => "(not given)".to_string(),
            }
        });
        Ok(rendered.into_owned())
    }
}
