// SPDX-License-Identifier: AGPL-3.0-or-later

//! Realtime VM streaming, chunked action execution, barge-in cancellation,
//! human takeover / agent presence state, and failure evidence ring buffer.

use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::broadcast;

const MANUAL_HOLD_TTL: Duration = Duration::from_secs(30 * 60);
const AGENT_PRESENCE_TTL_MS: u64 = 15_000;
const MAX_EVIDENCE_RUNS: usize = 10;
pub const MAX_LOGCAT_BYTES: usize = 64 * 1024;

pub fn truncate_tail_utf8(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes {
        return s.to_string();
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    s[start..].to_string()
}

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

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentPresence {
    pub actor: String,
    pub tool: String,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PresenceSnapshot {
    pub manual_held: Vec<String>,
    pub agents: HashMap<String, AgentPresence>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceItem {
    pub device_id: String,
    pub device_name: String,
    pub status: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error_code: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub screenshot: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub logcat: String,
    pub steps_run: usize,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvidenceRun {
    pub id: String,
    pub name: String,
    pub started_at_ms: u64,
    pub items: Vec<EvidenceItem>,
}

pub struct RealtimeHub {
    seq: AtomicU64,
    tx: broadcast::Sender<RealtimeEvent>,
    cancelled: Mutex<HashMap<String, u64>>,
    skills: Mutex<HashMap<String, CompiledSkill>>,
    manual_holds: Mutex<HashMap<String, Instant>>,
    agent_presence: Mutex<HashMap<String, AgentPresence>>,
    evidence: Mutex<VecDeque<EvidenceRun>>,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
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
            manual_holds: Mutex::new(HashMap::new()),
            agent_presence: Mutex::new(HashMap::new()),
            evidence: Mutex::new(VecDeque::new()),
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

    pub fn set_manual_control(&self, device_id: &str, held: bool) {
        let mut holds = self.manual_holds.lock().unwrap();
        if held {
            self.barge_in_cancel(device_id);
            holds.insert(device_id.to_string(), Instant::now() + MANUAL_HOLD_TTL);
        } else {
            holds.remove(device_id);
        }
        drop(holds);
        self.emit(device_id, "manual_control", json!({"held": held}));
    }

    pub fn touch_manual_control(&self, device_id: &str) {
        let mut holds = self.manual_holds.lock().unwrap();
        if let Some(exp) = holds.get_mut(device_id) {
            *exp = Instant::now() + MANUAL_HOLD_TTL;
        }
    }

    pub fn is_manual_control(&self, device_id: &str) -> bool {
        let mut holds = self.manual_holds.lock().unwrap();
        let now = Instant::now();
        holds.retain(|_, exp| *exp > now);
        holds.contains_key(device_id)
    }

    pub fn set_agent_activity(&self, device_id: &str, actor: &str, tool: &str) {
        let entry = AgentPresence {
            actor: actor.to_string(),
            tool: tool.to_string(),
            updated_at_ms: now_ms(),
        };
        self.agent_presence
            .lock()
            .unwrap()
            .insert(device_id.to_string(), entry.clone());
        self.emit(device_id, "agent_presence", json!(entry));
    }

    pub fn clear_agent_activity(&self, device_id: &str) {
        self.agent_presence.lock().unwrap().remove(device_id);
        self.emit(device_id, "agent_presence", Value::Null);
    }

    pub fn emit_gesture(&self, device_id: &str, actor: &str, tool: &str, gesture: Value) {
        self.emit(
            device_id,
            "agent_gesture",
            json!({
                "actor": actor,
                "tool": tool,
                "gesture": gesture,
                "atMs": now_ms(),
            }),
        );
    }

    pub fn presence_snapshot(&self) -> PresenceSnapshot {
        let now = Instant::now();
        let mut holds = self.manual_holds.lock().unwrap();
        holds.retain(|_, exp| *exp > now);
        let mut manual_held: Vec<String> = holds.keys().cloned().collect();
        manual_held.sort();
        drop(holds);

        let cutoff = now_ms().saturating_sub(AGENT_PRESENCE_TTL_MS);
        let mut agents = self.agent_presence.lock().unwrap();
        agents.retain(|_, p| p.updated_at_ms >= cutoff);
        PresenceSnapshot {
            manual_held,
            agents: agents.clone(),
        }
    }

    pub fn record_evidence_run(&self, mut run: EvidenceRun) -> EvidenceRun {
        if run.started_at_ms == 0 {
            run.started_at_ms = now_ms();
        }
        if run.id.is_empty() {
            let seq = self.seq.fetch_add(1, Ordering::Relaxed);
            run.id = format!("run-{}-{seq}", run.started_at_ms);
        }
        let mut q = self.evidence.lock().unwrap();
        q.push_front(run.clone());
        while q.len() > MAX_EVIDENCE_RUNS {
            q.pop_back();
        }
        drop(q);
        self.emit(
            "",
            "evidence_recorded",
            json!({"id": run.id, "name": run.name, "count": run.items.len()}),
        );
        run
    }

    pub fn list_evidence_runs(&self) -> Vec<EvidenceRun> {
        self.evidence.lock().unwrap().iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_control_presence_and_evidence_ring_buffer() {
        let hub = RealtimeHub::new();
        assert!(!hub.is_manual_control("d1"));
        hub.set_manual_control("d1", true);
        assert!(hub.is_manual_control("d1"));
        hub.set_agent_activity("d1", "mcp", "device_tap");
        let snap = hub.presence_snapshot();
        assert_eq!(snap.manual_held, vec!["d1".to_string()]);
        assert_eq!(snap.agents["d1"].tool, "device_tap");

        hub.set_manual_control("d1", false);
        assert!(!hub.is_manual_control("d1"));
        assert_ne!(hub.cancel_generation("d1"), 0);
        assert_eq!(hub.cancel_generation("d2"), 0);

        for i in 0..12 {
            hub.record_evidence_run(EvidenceRun {
                id: format!("r{i}"),
                name: format!("run-{i}"),
                started_at_ms: i as u64 + 1,
                items: Vec::new(),
            });
        }
        let runs = hub.list_evidence_runs();
        assert_eq!(runs.len(), MAX_EVIDENCE_RUNS);
        assert_eq!(runs[0].id, "r11");
        assert_eq!(runs[9].id, "r2");
    }
}
