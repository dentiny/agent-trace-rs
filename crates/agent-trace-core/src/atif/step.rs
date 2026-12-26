//! ATIF-v1.8 wire step representation.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::atif::{
    is_none_or_empty, is_none_or_empty_map, AtifMetrics, AtifObservation, AtifSource, AtifToolCall,
};
use crate::error::Result;

/// Wire representation of a single ATIF-v1.8 step object.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtifStep {
    /// 1-based monotonic step identifier within a trajectory.
    pub step_id: i64,
    /// Optional ISO-8601 / RFC-3339 event timestamp.
    #[serde(default, skip_serializing_if = "is_none_or_empty")]
    pub timestamp: Option<String>,
    /// Speaker / origin (`system`, `user`, or `agent`).
    pub source: AtifSource,
    /// Model identifier for agent turns, if known.
    #[serde(default, skip_serializing_if = "is_none_or_empty")]
    pub model_name: Option<String>,
    /// Primary textual message content (always present in ATIF-v1.8, may be empty).
    #[serde(default)]
    pub message: String,
    /// Optional chain-of-thought / thinking content.
    #[serde(default, skip_serializing_if = "is_none_or_empty")]
    pub reasoning_content: Option<String>,
    /// Tool invocations emitted during this step.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<AtifToolCall>,
    /// Tool outputs observed during this step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub observation: Option<AtifObservation>,
    /// Token and cost metrics for this step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metrics: Option<AtifMetrics>,
    /// Harness-specific extension metadata object.
    #[serde(default, skip_serializing_if = "is_none_or_empty_map")]
    pub extra: Option<Map<String, Value>>,
}

impl AtifStep {
    /// Serialize this step to a compact ATIF-v1.8 JSON object string.
    ///
    /// # Errors
    ///
    /// Returns [`crate::TraceError::Json`] if `serde_json` serialization fails.
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn step_json_matches_atif_v1_8_wire_format() {
        let step = AtifStep {
            step_id: 1,
            timestamp: None,
            source: AtifSource::Agent,
            model_name: Some("gemini-3".to_owned()),
            message: "answer".to_owned(),
            reasoning_content: Some("think".to_owned()),
            tool_calls: vec![AtifToolCall::from_arguments_value(
                "fc_1",
                "grep",
                Some(json!({"q": "foo"})),
            )],
            observation: None,
            metrics: Some(AtifMetrics {
                input_tokens: Some(50),
                cached_tokens: None,
                output_tokens: Some(12),
                cost_usd: None,
            }),
            extra: None,
        };

        let json_str = step.to_json().unwrap();
        assert_eq!(
            json_str,
            r#"{"step_id":1,"source":"agent","model_name":"gemini-3","message":"answer","reasoning_content":"think","tool_calls":[{"tool_call_id":"fc_1","function_name":"grep","arguments":{"q":"foo"}}],"metrics":{"prompt_tokens":50,"completion_tokens":12}}"#
        );

        let parsed: AtifStep = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed, step);
    }
}
