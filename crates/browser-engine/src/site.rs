// SPDX-License-Identifier: AGPL-3.0-or-later

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

pub const OTHER: &str = "other";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Site {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub group: String,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    pub start_url: String,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub start_urls: HashMap<String, String>,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub color: String,
    #[serde(default)]
    pub custom: bool,
}

impl Site {
    pub fn start_url_for(&self, cc: &str) -> &str {
        self.start_urls
            .get(&cc.to_uppercase())
            .map(String::as_str)
            .unwrap_or(&self.start_url)
    }

    pub fn is_start_url(&self, u: &str) -> bool {
        if u.is_empty() {
            return false;
        }
        if u == self.start_url {
            return true;
        }
        self.start_urls.values().any(|v| v == u)
    }
}

static BUILTIN: OnceLock<Vec<Site>> = OnceLock::new();

pub fn builtin() -> Vec<Site> {
    BUILTIN
        .get_or_init(|| {
            serde_json::from_str(include_str!("../catalog.json"))
                .expect("embedded site catalog.json must be valid")
        })
        .clone()
}
