// SPDX-License-Identifier: AGPL-3.0-or-later

use std::fs;
use std::path::PathBuf;
use std::sync::OnceLock;

use chrono::{SecondsFormat, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedFlow {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub surface: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub runs: i32,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub heals: i32,
    #[serde(default)]
    pub steps: Vec<Value>,
}

fn is_zero(v: &i32) -> bool {
    *v == 0
}

fn valid_flow_name() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$").unwrap())
}

#[derive(Debug, Clone)]
pub struct FlowStore {
    pub dir: PathBuf,
}

impl FlowStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    fn path(&self, name: &str) -> Result<PathBuf, String> {
        let name = name.trim();
        if !valid_flow_name().is_match(name) {
            return Err("flow name must be 1-64 characters of letters, digits, ., _, -".into());
        }
        if self.dir.as_os_str().is_empty() {
            return Err("flow storage directory is not configured".into());
        }
        Ok(self.dir.join(format!("{name}.json")))
    }

    pub fn save(&self, mut f: SavedFlow) -> Result<SavedFlow, String> {
        let p = self.path(&f.name)?;
        fs::create_dir_all(&self.dir).map_err(|e| e.to_string())?;
        let now = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
        if let Ok(prev) = self.load(&f.name) {
            if f.created_at.is_empty() {
                f.created_at = prev.created_at;
            }
            if f.runs == 0 {
                f.runs = prev.runs;
            }
            if f.heals == 0 {
                f.heals = prev.heals;
            }
        }
        if f.created_at.is_empty() {
            f.created_at = now.clone();
        }
        f.updated_at = now;
        let bytes = serde_json::to_vec_pretty(&f).map_err(|e| e.to_string())?;
        let tmp = p.with_extension("json.part");
        fs::write(&tmp, bytes).map_err(|e| e.to_string())?;
        fs::rename(&tmp, &p).map_err(|e| e.to_string())?;
        Ok(f)
    }

    pub fn load(&self, name: &str) -> Result<SavedFlow, String> {
        let p = self.path(name)?;
        let bytes = fs::read(&p).map_err(|e| e.to_string())?;
        serde_json::from_slice(&bytes).map_err(|e| e.to_string())
    }

    pub fn list(&self) -> Result<Vec<SavedFlow>, String> {
        if self.dir.as_os_str().is_empty() || !self.dir.exists() {
            return Ok(Vec::new());
        }
        let mut out = Vec::new();
        for entry in fs::read_dir(&self.dir).map_err(|e| e.to_string())? {
            let entry = entry.map_err(|e| e.to_string())?;
            if entry.file_type().map(|t| t.is_dir()).unwrap_or(true) {
                continue;
            }
            let fname = entry.file_name().to_string_lossy().into_owned();
            if let Some(name) = fname.strip_suffix(".json")
                && let Ok(f) = self.load(name)
            {
                out.push(f);
            }
        }
        out.sort_by(|a, b| a.name.cmp(&b.name));
        Ok(out)
    }

    pub fn delete(&self, name: &str) -> Result<(), String> {
        let p = self.path(name)?;
        fs::remove_file(p).map_err(|e| e.to_string())
    }
}
