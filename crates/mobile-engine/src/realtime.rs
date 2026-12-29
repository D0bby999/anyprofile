// SPDX-License-Identifier: AGPL-3.0-or-later

//! Realtime VM streaming, chunked action execution, barge-in cancellation, and Hivemind skill runner.

use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::sync::broadcast;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RealtimeEvent {
    pub device_id: String,
    pub seq: u64,
    pub kind: String,
    pub payload: Value,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CompiledSkill {
    pub name: String,
    pub target: String,
    pub steps: Vec<Value>,
}

pub struct RealtimeHub {
    seq: AtomicU64,
    tx: broadcast::Sender<RealtimeEvent>,
    cancelled: Mutex<HashMap<String, u64>>,
    skills: Mutex<HashMap<String, CompiledSkill>>,
}

impl Default for RealtimeHub {
    fn default() -> Self {
        Self::new()
    }
}

impl RealtimeHub {
    pub fn new() -> Self {
        let (tx, _) = broadcast::channel(512);
        Self {
            seq: AtomicU64::new(1),
            tx,
            cancelled: Mutex::new(HashMap::new()),
            skills: Mutex::new(HashMap::new()),
        }
    }

    pub fn emit(&self, device_id: &str, kind: &str, payload: Value) {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let _ = self.tx.send(RealtimeEvent {
            device_id: device_id.to_string(),
            seq,
            kind: kind.to_string(),
            payload,
        });
    }

    pub fn subscribe(&self) -> broadcast::Receiver<RealtimeEvent> {
        self.tx.subscribe()
    }

    pub fn barge_in_cancel(&self, target_id: &str) -> u64 {
        let generation = self.seq.fetch_add(1, Ordering::Relaxed);
        self.cancelled
            .lock()
            .unwrap()
            .insert(target_id.to_string(), generation);
        generation
    }

    pub fn cancel_generation(&self, target_id: &str) -> u64 {
        *self.cancelled.lock().unwrap().get(target_id).unwrap_or(&0)
    }

    pub fn save_skill(&self, skill: CompiledSkill) {
        self.skills
            .lock()
            .unwrap()
            .insert(skill.name.clone(), skill);
    }

    pub fn get_skill(&self, name: &str) -> Option<CompiledSkill> {
        self.skills.lock().unwrap().get(name).cloned()
    }
}
