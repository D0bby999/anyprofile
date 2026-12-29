// SPDX-License-Identifier: AGPL-3.0-or-later

//! Physical USB ADB devices, legacy emulator connectors (MuMu12 / LDPlayer / VM), macro & input sync.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::adb::Adb;
use crate::types::ViewInputEvent;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MacroStep {
    pub delay_ms: u64,
    pub event: ViewInputEvent,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncJitter {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub delay_min_ms: i64,
    #[serde(default)]
    pub delay_max_ms: i64,
    #[serde(default)]
    pub offset_px: i32,
}

#[derive(Default)]
pub struct SyncCoordinator {
    master: Mutex<Option<String>>,
    slaves: Mutex<HashSet<String>>,
    jitter: Mutex<SyncJitter>,
    macros: Mutex<HashMap<String, Vec<MacroStep>>>,
}

impl SyncCoordinator {
    pub fn start(&self, master: String, slaves: Vec<String>, jitter: SyncJitter) {
        *self.master.lock().unwrap() = Some(master);
        *self.jitter.lock().unwrap() = jitter;
        let mut s = self.slaves.lock().unwrap();
        s.clear();
        for id in slaves {
            s.insert(id);
        }
    }

    pub fn stop_and_take(&self) -> Option<(String, Vec<String>)> {
        let master = self.master.lock().unwrap().take()?;
        let slaves: Vec<String> = self.slaves.lock().unwrap().drain().collect();
        *self.jitter.lock().unwrap() = SyncJitter::default();
        Some((master, slaves))
    }

    pub fn status(&self) -> (bool, String, Vec<String>, SyncJitter) {
        let master = self.master.lock().unwrap().clone().unwrap_or_default();
        let mut slaves: Vec<String> = self.slaves.lock().unwrap().iter().cloned().collect();
        slaves.sort();
        let jitter = self.jitter.lock().unwrap().clone();
        (!master.is_empty(), master, slaves, jitter)
    }

    pub fn set_group(&self, master: Option<String>, slaves: Vec<String>) {
        *self.master.lock().unwrap() = master;
        let mut s = self.slaves.lock().unwrap();
        s.clear();
        for id in slaves {
            s.insert(id);
        }
    }

    pub fn targets_for(&self, source_id: &str) -> Option<(Vec<String>, SyncJitter)> {
        if self.master.lock().unwrap().as_deref() != Some(source_id) {
            return None;
        }
        let targets: Vec<String> = self
            .slaves
            .lock()
            .unwrap()
            .iter()
            .filter(|id| id.as_str() != source_id)
            .cloned()
            .collect();
        if targets.is_empty() {
            return None;
        }
        Some((targets, self.jitter.lock().unwrap().clone()))
    }

    pub fn save_macro(&self, name: &str, steps: Vec<MacroStep>) {
        self.macros.lock().unwrap().insert(name.to_string(), steps);
    }

    pub fn get_macro(&self, name: &str) -> Option<Vec<MacroStep>> {
        self.macros.lock().unwrap().get(name).cloned()
    }
}

pub struct PhysicalDriver {
    adb_bin: PathBuf,
}

impl PhysicalDriver {
    pub fn new(adb_bin: impl Into<PathBuf>) -> Self {
        Self {
            adb_bin: adb_bin.into(),
        }
    }

    pub async fn discover_serials(&self) -> Result<Vec<String>, String> {
        Adb::list_usb_devices(&self.adb_bin).await
    }

    pub fn adb_for(&self, serial: &str) -> Adb {
        Adb::new(&self.adb_bin, serial)
    }
}
