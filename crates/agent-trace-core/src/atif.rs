//! ATIF-v1.8 trajectory schema types and compact JSON serializers.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::delta::{NormalizedTraceStep, SessionMetadataUpdate};
use crate::error::{Result, TraceError};

/// Target ATIF schema version emitted by serializers in this crate.
pub const ATIF_SCHEMA_VERSION: &str = "ATIF-v1.8";

/// ATIF-v1.8 step speaker / origin.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AtifSource {
    /// System or developer prompt / control event.
    System,
    /// Human / end-user message or observation.
    User,
    /// Coding agent / model turn.
    #[default]
    Agent,
}

impl AtifSource {
    /// Map raw harness role/speaker strings into an ATIF-v1.8 source.
    pub fn normalize(raw_role: &str) -> Self {
        match raw_role.trim().to_ascii_lowercase().as_str() {
            "user" | "human" => Self::User,
            "system" | "developer" => Self::System,
            _ => Self::Agent,
        }
    }

    /// Return the canonical lowercase ATIF-v1.8 string representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::User => "user",
            Self::Agent => "agent",
        }
    }
}

impl fmt::Display for AtifSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for AtifSource {
    type Err = TraceError;

    fn from_str(s: &str) -> Result<Self> {
        match s {
            "system" => Ok(Self::System),
            "user" => Ok(Self::User),
            "agent" => Ok(Self::Agent),
            other => Err(TraceError::InvalidSource(other.to_owned())),
        }
    }
}

/// A single tool / function invocation recorded on an ATIF step.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtifToolCall {
    /// Harness-provided call identifier used to correlate with observation results.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool_call_id: String,
    /// Invoked tool or function name.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub function_name: String,
    /// Structured JSON object arguments (always an object in ATIF-v1.8).
    #[serde(default)]
    pub arguments: Map<String, Value>,
}

impl AtifToolCall {
    /// Build a tool call from a raw JSON arguments string.
    ///
    /// Empty strings produce `{}`; valid JSON objects are preserved directly; non-object
    /// or malformed strings are wrapped as `{"raw": <input>}` to keep ATIF output valid.
    pub fn from_arguments_json(
        tool_call_id: impl Into<String>,
        function_name: impl Into<String>,
        raw_arguments: &str,
    ) -> Self {
        let arguments = parse_arguments_json(raw_arguments);
        Self {
            tool_call_id: tool_call_id.into(),
            function_name: function_name.into(),
            arguments,
        }
    }

    /// Build a tool call from an already-parsed JSON [`Value`].
    ///
    /// Objects are stored directly; strings are parsed via [`Self::from_arguments_json`];
    /// `null` becomes `{}`; other JSON values are wrapped as `{"raw": <serialized>}`.
    pub fn from_arguments_value(
        tool_call_id: impl Into<String>,
        function_name: impl Into<String>,
        value: Option<Value>,
    ) -> Self {
        let arguments = match value {
            None | Some(Value::Null) => Map::new(),
            Some(Value::Object(map)) => map,
            Some(Value::String(s)) => parse_arguments_json(&s),
            Some(other) => {
                let mut map = Map::new();
                map.insert("raw".to_owned(), Value::String(other.to_string()));
                map
            }
        };
        Self {
            tool_call_id: tool_call_id.into(),
            function_name: function_name.into(),
            arguments,
        }
    }
}

fn parse_arguments_json(raw: &str) -> Map<String, Value> {
    if raw.is_empty() {
        return Map::new();
    }
    if let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw) {
        return map;
    }
    let mut wrapped = Map::new();
    wrapped.insert("raw".to_owned(), Value::String(raw.to_owned()));
    wrapped
}

/// Output from a single tool invocation captured in an ATIF observation.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtifObservationResult {
    /// Corresponding [`AtifToolCall::tool_call_id`], when available.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub source_call_id: String,
    /// Textual observation payload.
    #[serde(default)]
    pub content: String,
}

/// ATIF-v1.8 observation container (`{"results": [...]}`).
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtifObservation {
    /// Individual observation results returned for this step.
    pub results: Vec<AtifObservationResult>,
}

impl AtifObservation {
    /// Returns `true` when there are no observation results.
    pub fn is_empty(&self) -> bool {
        self.results.is_empty()
    }
}

/// Token usage and cost metrics for a single ATIF-v1.8 step.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtifMetrics {
    /// Input / prompt tokens consumed (serialized as `prompt_tokens` in ATIF-v1.8).
    #[serde(
        rename = "prompt_tokens",
        alias = "input_tokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub input_tokens: Option<i64>,
    /// Prompt tokens served from cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<i64>,
    /// Output / completion tokens produced (serialized as `completion_tokens` in ATIF-v1.8).
    #[serde(
        rename = "completion_tokens",
        alias = "output_tokens",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub output_tokens: Option<i64>,
    /// Step cost in USD, if reported by the harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_usd: Option<f64>,
}

impl AtifMetrics {
    /// Returns `true` when no token or cost fields are populated.
    pub const fn is_empty(&self) -> bool {
        self.input_tokens.is_none()
            && self.cached_tokens.is_none()
            && self.output_tokens.is_none()
            && self.cost_usd.is_none()
    }

    /// Accumulate another step's metrics into `self`.
    pub fn accumulate(&mut self, other: &Self) {
        if let Some(v) = other.input_tokens {
            *self.input_tokens.get_or_insert(0) += v;
        }
        if let Some(v) = other.cached_tokens {
            *self.cached_tokens.get_or_insert(0) += v;
        }
        if let Some(v) = other.output_tokens {
            *self.output_tokens.get_or_insert(0) += v;
        }
        if let Some(v) = other.cost_usd {
            *self.cost_usd.get_or_insert(0.0) += v;
        }
    }
}

#[allow(clippy::ref_option)]
fn is_none_or_empty(opt: &Option<String>) -> bool {
    opt.as_deref().is_none_or(str::is_empty)
}

#[allow(clippy::ref_option)]
fn is_none_or_empty_map(opt: &Option<Map<String, Value>>) -> bool {
    opt.as_ref().is_none_or(Map::is_empty)
}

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

/// Agent metadata block inside an ATIF-v1.8 trajectory document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtifAgent {
    /// Harness / agent name (e.g. `claude-code`, `codex`, `cursor`, `antigravity`).
    pub name: String,
    /// Primary model identifier observed during the session.
    #[serde(default, skip_serializing_if = "is_none_or_empty")]
    pub model_name: Option<String>,
}

/// Aggregated metrics across all steps in an ATIF-v1.8 trajectory document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtifFinalMetrics {
    /// Sum of `prompt_tokens` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_prompt_tokens: Option<i64>,
    /// Sum of `cached_tokens` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cached_tokens: Option<i64>,
    /// Sum of `completion_tokens` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_completion_tokens: Option<i64>,
    /// Sum of `cost_usd` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
    /// Total number of steps in the trajectory or segment.
    pub total_steps: i64,
}

/// Complete ATIF-v1.8 trajectory JSON document for a session or segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtifTrajectory {
    /// Schema identifier (`ATIF-v1.8`).
    pub schema_version: String,
    /// Session identifier within the harness.
    pub session_id: String,
    /// Agent / harness metadata.
    pub agent: AtifAgent,
    /// Ordered ATIF-v1.8 steps.
    pub steps: Vec<AtifStep>,
    /// Aggregated token/cost totals (omitted when no step reported metrics).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_metrics: Option<AtifFinalMetrics>,
}

impl AtifTrajectory {
    /// Construct an ATIF-v1.8 trajectory document from normalized steps and session metadata.
    pub fn from_normalized(
        harness: impl Into<String>,
        session_id: impl Into<String>,
        meta: &SessionMetadataUpdate,
        steps: &[NormalizedTraceStep],
        first_step_id: i64,
    ) -> Self {
        let mut atif_steps = Vec::with_capacity(steps.len());
        let mut total_metrics = AtifMetrics::default();

        for (offset, step) in steps.iter().enumerate() {
            let step_id = first_step_id + i64::try_from(offset).unwrap_or(i64::MAX);
            atif_steps.push(step.to_atif_step(step_id));
            total_metrics.accumulate(&step.metrics);
        }

        let final_metrics = if total_metrics.is_empty() {
            None
        } else {
            Some(AtifFinalMetrics {
                total_prompt_tokens: total_metrics.input_tokens,
                total_cached_tokens: total_metrics.cached_tokens,
                total_completion_tokens: total_metrics.output_tokens,
                total_cost_usd: total_metrics.cost_usd,
                total_steps: i64::try_from(steps.len()).unwrap_or(i64::MAX),
            })
        };

        Self {
            schema_version: ATIF_SCHEMA_VERSION.to_owned(),
            session_id: session_id.into(),
            agent: AtifAgent {
                name: harness.into(),
                model_name: meta.model_name.clone().filter(|m| !m.is_empty()),
            },
            steps: atif_steps,
            final_metrics,
        }
    }

    /// Perform basic structural validation against ATIF-v1.8 invariants.
    ///
    /// # Errors
    ///
    /// Returns [`TraceError::Validation`] if `schema_version` is not [`ATIF_SCHEMA_VERSION`],
    /// `session_id` or `agent.name` is blank, or `step_id` values are not positive and
    /// strictly increasing.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != ATIF_SCHEMA_VERSION {
            return Err(TraceError::Validation(format!(
                "unsupported schema_version '{}', expected '{ATIF_SCHEMA_VERSION}'",
                self.schema_version
            )));
        }
        if self.session_id.trim().is_empty() {
            return Err(TraceError::Validation(
                "session_id must not be empty".to_owned(),
            ));
        }
        if self.agent.name.trim().is_empty() {
            return Err(TraceError::Validation(
                "agent.name must not be empty".to_owned(),
            ));
        }
        let mut prev_step_id: Option<i64> = None;
        for step in &self.steps {
            if step.step_id < 1 {
                return Err(TraceError::Validation(format!(
                    "step_id {} must be >= 1",
                    step.step_id
                )));
            }
            if let Some(prev) = prev_step_id {
                if step.step_id <= prev {
                    return Err(TraceError::Validation(format!(
                        "step_id {} is not strictly increasing after {prev}",
                        step.step_id
                    )));
                }
            }
            prev_step_id = Some(step.step_id);
        }
        Ok(())
    }
}

/// Serialize tool calls to a compact ATIF-v1.8 JSON array, or `None` when empty.
///
/// # Errors
///
/// Returns [`TraceError::Json`] if `serde_json` serialization fails.
pub fn serialize_tool_calls_json(tool_calls: &[AtifToolCall]) -> Result<Option<String>> {
    if tool_calls.is_empty() {
        return Ok(None);
    }
    Ok(Some(serde_json::to_string(tool_calls)?))
}

/// Serialize observation results to a compact ATIF-v1.8 `{"results":[...]}` JSON object,
/// or `None` when empty.
///
/// # Errors
///
/// Returns [`TraceError::Json`] if `serde_json` serialization fails.
pub fn serialize_observation_json(
    observations: &[AtifObservationResult],
) -> Result<Option<String>> {
    if observations.is_empty() {
        return Ok(None);
    }
    let obs = AtifObservation {
        results: observations.to_vec(),
    };
    Ok(Some(serde_json::to_string(&obs)?))
}

/// Serialize a single normalized step into a compact ATIF-v1.8 step JSON object.
///
/// # Errors
///
/// Returns [`TraceError::Json`] if `serde_json` serialization fails.
pub fn serialize_step_json(step: &NormalizedTraceStep, step_id: i64) -> Result<String> {
    let atif_step = step.to_atif_step(step_id);
    Ok(serde_json::to_string(&atif_step)?)
}

/// Serialize a complete ATIF-v1.8 trajectory JSON document for a session or segment.
///
/// # Errors
///
/// Returns [`TraceError::Json`] if `serde_json` serialization fails.
pub fn serialize_trajectory_json(
    harness: &str,
    session_id: &str,
    meta: &SessionMetadataUpdate,
    steps: &[NormalizedTraceStep],
    first_step_id: i64,
) -> Result<String> {
    let trajectory =
        AtifTrajectory::from_normalized(harness, session_id, meta, steps, first_step_id);
    Ok(serde_json::to_string(&trajectory)?)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn source_normalization_and_strict_parsing() {
        assert_eq!(AtifSource::normalize("user"), AtifSource::User);
        assert_eq!(AtifSource::normalize("Human"), AtifSource::User);
        assert_eq!(AtifSource::normalize("SYSTEM"), AtifSource::System);
        assert_eq!(AtifSource::normalize("developer"), AtifSource::System);
        assert_eq!(AtifSource::normalize("assistant"), AtifSource::Agent);
        assert_eq!(AtifSource::normalize("model"), AtifSource::Agent);
        assert_eq!(AtifSource::normalize(""), AtifSource::Agent);

        assert_eq!("system".parse::<AtifSource>().unwrap(), AtifSource::System);
        assert_eq!("user".parse::<AtifSource>().unwrap(), AtifSource::User);
        assert_eq!("agent".parse::<AtifSource>().unwrap(), AtifSource::Agent);
        assert!("assistant".parse::<AtifSource>().is_err());
    }

    #[test]
    fn tool_call_arguments_normalization() {
        let empty = AtifToolCall::from_arguments_json("c1", "ls", "");
        assert!(empty.arguments.is_empty());

        let obj = AtifToolCall::from_arguments_json("c2", "shell", r#"{"cmd":"ls"}"#);
        assert_eq!(obj.arguments.get("cmd"), Some(&json!("ls")));

        let non_obj = AtifToolCall::from_arguments_json("c3", "eval", "[1,2,3]");
        assert_eq!(non_obj.arguments.get("raw"), Some(&json!("[1,2,3]")));

        let malformed = AtifToolCall::from_arguments_json("c4", "bad", "{not-json");
        assert_eq!(malformed.arguments.get("raw"), Some(&json!("{not-json")));

        let from_val = AtifToolCall::from_arguments_value("c5", "grep", Some(json!({"q": "foo"})));
        assert_eq!(from_val.arguments.get("q"), Some(&json!("foo")));
    }

    #[test]
    fn step_json_matches_atif_v1_8_wire_format() {
        let step = NormalizedTraceStep {
            file_key: "/tmp/ag.jsonl".to_owned(),
            harness: "antigravity".to_owned(),
            session_id: "ag_real".to_owned(),
            generation: 1,
            line_offset: 0,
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
            observations: Vec::new(),
            metrics: AtifMetrics {
                input_tokens: Some(50),
                cached_tokens: None,
                output_tokens: Some(12),
                cost_usd: None,
            },
            extra: None,
        };

        let json_str = serialize_step_json(&step, 1).unwrap();
        assert_eq!(
            json_str,
            r#"{"step_id":1,"source":"agent","model_name":"gemini-3","message":"answer","reasoning_content":"think","tool_calls":[{"tool_call_id":"fc_1","function_name":"grep","arguments":{"q":"foo"}}],"metrics":{"prompt_tokens":50,"completion_tokens":12}}"#
        );

        let parsed: AtifStep = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed, step.to_atif_step(1));
    }

    #[test]
    fn observation_and_tool_calls_serializers_skip_when_empty() {
        assert_eq!(serialize_tool_calls_json(&[]).unwrap(), None);
        assert_eq!(serialize_observation_json(&[]).unwrap(), None);

        let obs = vec![AtifObservationResult {
            source_call_id: "call_1".to_owned(),
            content: "ok".to_owned(),
        }];
        assert_eq!(
            serialize_observation_json(&obs).unwrap().as_deref(),
            Some(r#"{"results":[{"source_call_id":"call_1","content":"ok"}]}"#)
        );
    }

    #[test]
    fn trajectory_aggregates_final_metrics_and_validates() {
        let meta = SessionMetadataUpdate {
            harness: "claude-code".to_owned(),
            session_id: "sess-1".to_owned(),
            model_name: Some("claude-sonnet-4".to_owned()),
            ..SessionMetadataUpdate::default()
        };
        let steps = vec![
            NormalizedTraceStep {
                harness: "claude-code".to_owned(),
                session_id: "sess-1".to_owned(),
                source: AtifSource::User,
                message: "hi".to_owned(),
                ..NormalizedTraceStep::default()
            },
            NormalizedTraceStep {
                harness: "claude-code".to_owned(),
                session_id: "sess-1".to_owned(),
                source: AtifSource::Agent,
                model_name: Some("claude-sonnet-4".to_owned()),
                message: "hello".to_owned(),
                metrics: AtifMetrics {
                    input_tokens: Some(100),
                    cached_tokens: Some(40),
                    output_tokens: Some(25),
                    cost_usd: Some(0.01),
                },
                ..NormalizedTraceStep::default()
            },
        ];

        let trajectory = AtifTrajectory::from_normalized("claude-code", "sess-1", &meta, &steps, 1);
        trajectory.validate().unwrap();
        assert_eq!(trajectory.schema_version, ATIF_SCHEMA_VERSION);
        assert_eq!(trajectory.steps.len(), 2);
        assert_eq!(trajectory.steps[0].step_id, 1);
        assert_eq!(trajectory.steps[1].step_id, 2);

        let final_metrics = trajectory.final_metrics.as_ref().unwrap();
        assert_eq!(final_metrics.total_prompt_tokens, Some(100));
        assert_eq!(final_metrics.total_cached_tokens, Some(40));
        assert_eq!(final_metrics.total_completion_tokens, Some(25));
        assert_eq!(final_metrics.total_cost_usd, Some(0.01));
        assert_eq!(final_metrics.total_steps, 2);

        let serialized =
            serialize_trajectory_json("claude-code", "sess-1", &meta, &steps, 1).unwrap();
        let roundtrip: AtifTrajectory = serde_json::from_str(&serialized).unwrap();
        assert_eq!(roundtrip, trajectory);
    }

    #[test]
    fn trajectory_omits_final_metrics_when_no_step_reports_usage() {
        let meta = SessionMetadataUpdate::default();
        let steps = vec![NormalizedTraceStep {
            source: AtifSource::User,
            message: "ping".to_owned(),
            ..NormalizedTraceStep::default()
        }];
        let trajectory = AtifTrajectory::from_normalized("cursor", "s1", &meta, &steps, 1);
        assert!(trajectory.final_metrics.is_none());
        let json_str = serde_json::to_string(&trajectory).unwrap();
        assert!(!json_str.contains("final_metrics"));
    }

    #[test]
    fn trajectory_validation_rejects_bad_invariants() {
        let mut traj = AtifTrajectory {
            schema_version: "ATIF-v0.1".to_owned(),
            session_id: "s1".to_owned(),
            agent: AtifAgent {
                name: "codex".to_owned(),
                model_name: None,
            },
            steps: Vec::new(),
            final_metrics: None,
        };
        assert!(traj.validate().is_err());

        traj.schema_version = ATIF_SCHEMA_VERSION.to_owned();
        traj.steps.push(AtifStep {
            step_id: 2,
            timestamp: None,
            source: AtifSource::User,
            model_name: None,
            message: "a".to_owned(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            observation: None,
            metrics: None,
            extra: None,
        });
        traj.steps.push(AtifStep {
            step_id: 2,
            timestamp: None,
            source: AtifSource::Agent,
            model_name: None,
            message: "b".to_owned(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            observation: None,
            metrics: None,
            extra: None,
        });
        assert!(traj.validate().is_err());
    }
}
