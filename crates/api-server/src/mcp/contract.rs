// SPDX-License-Identifier: AGPL-3.0-or-later

//! Structured MCP error contract for mobile tools (`code`, `phase`, `effect`, `retryable`).

use serde::Serialize;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorPhase {
    Preflight,
    Observation,
    Execution,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ErrorEffect {
    None,
    Unknown,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StructuredError {
    pub code: &'static str,
    pub phase: ErrorPhase,
    pub effect: ErrorEffect,
    pub retryable: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub target: String,
    pub message: String,
}

impl StructuredError {
    pub fn preflight(code: &'static str, target: impl Into<String>, msg: impl Into<String>) -> Self {
        Self {
            code,
            phase: ErrorPhase::Preflight,
            effect: ErrorEffect::None,
            retryable: matches!(code, "SNAPSHOT_CHANGED" | "DEVICE_BUSY"),
            target: target.into(),
            message: msg.into(),
        }
    }

    pub fn observation(
        code: &'static str,
        target: impl Into<String>,
        msg: impl Into<String>,
    ) -> Self {
        Self {
            code,
            phase: ErrorPhase::Observation,
            effect: ErrorEffect::None,
            retryable: true,
            target: target.into(),
            message: msg.into(),
        }
    }

    pub fn execution(code: &'static str, target: impl Into<String>, msg: impl Into<String>) -> Self {
        Self {
            code,
            phase: ErrorPhase::Execution,
            effect: ErrorEffect::Unknown,
            retryable: false,
            target: target.into(),
            message: msg.into(),
        }
    }

    pub fn to_json_string(&self) -> String {
        serde_json::to_string(&json!({ "error": self })).unwrap_or_else(|_| self.message.clone())
    }
}

/// Parses an error string into a `structuredContent` payload if it carries a `StructuredError` JSON.
pub fn parse_structured_error(err: &str) -> Option<Value> {
    let val: Value = serde_json::from_str(err).ok()?;
    val.get("error").and_then(|e| e.get("code"))?;
    Some(val)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn structured_error_roundtrips_with_phase_and_effect() {
        let e = StructuredError::preflight("MANUAL_CONTROL", "dev-1", "held by human");
        let s = e.to_json_string();
        let parsed = parse_structured_error(&s).unwrap();
        assert_eq!(parsed["error"]["code"], "MANUAL_CONTROL");
        assert_eq!(parsed["error"]["phase"], "preflight");
        assert_eq!(parsed["error"]["effect"], "none");
        assert_eq!(parsed["error"]["retryable"], false);

        let ex = StructuredError::execution("EXECUTION_FAILED", "dev-1", "socket dropped");
        let parsed_ex = parse_structured_error(&ex.to_json_string()).unwrap();
        assert_eq!(parsed_ex["error"]["effect"], "unknown");
        assert_eq!(parsed_ex["error"]["retryable"], false);
    }
}
