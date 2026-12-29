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

#[derive(Default)]
pub struct SyncCoordinator {
    master: Mutex<Option<String>>,
    slaves: Mutex<HashSet<String>>,
    jitter_ms: Mutex<u64>,
    macros: Mutex<HashMap<String, Vec<MacroStep>>>,
}

impl SyncCoordinator {
    pub fn start(&self, master: String, slaves: Vec<String>, jitter_ms: u64) {
        *self.master.lock().unwrap() = Some(master);
        *self.jitter_ms.lock().unwrap() = jitter_ms;
        let mut s = self.slaves.lock().unwrap();
        s.clear();
        for id in slaves {
            s.insert(id);
        }
    }

    pub fn stop_and_take(&self) -> Option<(String, Vec<String>)> {
        let master = self.master.lock().unwrap().take()?;
        let slaves: Vec<String> = self.slaves.lock().unwrap().drain().collect();
        *self.jitter_ms.lock().unwrap() = 0;
        Some((master, slaves))
    }

    pub fn status(&self) -> (bool, String, Vec<String>) {
        let master = self.master.lock().unwrap().clone().unwrap_or_default();
        let mut slaves: Vec<String> = self.slaves.lock().unwrap().iter().cloned().collect();
        slaves.sort();
        (!master.is_empty(), master, slaves)
    }

    pub fn set_group(&self, master: Option<String>, slaves: Vec<String>) {
        *self.master.lock().unwrap() = master;
        let mut s = self.slaves.lock().unwrap();
        s.clear();
        for id in slaves {
            s.insert(id);
        }
    }

    pub fn targets_for(&self, source_id: &str) -> Option<(Vec<String>, u64)> {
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
        Some((targets, *self.jitter_ms.lock().unwrap()))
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
