//! ATIF-v1.8 trajectory schema types, validation, and compact JSON serializers.

pub mod step;
pub mod trajectory;

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::error::{Result, TraceError};

pub use step::AtifStep;
pub use trajectory::{AtifAgent, AtifFinalMetrics, AtifTrajectory};

/// Target ATIF schema version emitted by serializers in this crate.
pub const ATIF_SCHEMA_VERSION: &str = "ATIF-v1.8";

/// Canonical speaker role parsed from raw harness role strings.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Role {
    /// System or developer instruction role (`"system"`, `"developer"`).
    System,
    /// Human / end-user role (`"user"`, `"human"`).
    User,
    /// Agent / assistant / model role (`"assistant"`, `"model"`, `"agent"`).
    Agent,
    /// Unrecognized or empty role string.
    #[default]
    Unknown,
}

const ROLE_ALIASES: &[(&str, Role)] = &[
    ("user", Role::User),
    ("assistant", Role::Agent),
    ("model", Role::Agent),
    ("agent", Role::Agent),
    ("system", Role::System),
    ("human", Role::User),
    ("developer", Role::System),
];

/// Parse a raw harness role string (case-insensitively) into a [`Role`].
pub fn get_role(raw: &str) -> Role {
    let trimmed = raw.trim();
    ROLE_ALIASES
        .iter()
        .find_map(|&(alias, role)| trimmed.eq_ignore_ascii_case(alias).then_some(role))
        .unwrap_or(Role::Unknown)
}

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

impl From<Role> for AtifSource {
    fn from(role: Role) -> Self {
        match role {
            Role::System => Self::System,
            Role::User => Self::User,
            Role::Agent | Role::Unknown => Self::Agent,
        }
    }
}

impl AtifSource {
    /// Map raw harness role/speaker strings into an ATIF-v1.8 source.
    pub fn normalize(raw_role: &str) -> Self {
        get_role(raw_role).into()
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
pub(crate) fn is_none_or_empty(opt: &Option<String>) -> bool {
    opt.as_deref().is_none_or(str::is_empty)
}

#[allow(clippy::ref_option)]
pub(crate) fn is_none_or_empty_map(opt: &Option<Map<String, Value>>) -> bool {
    opt.as_ref().is_none_or(Map::is_empty)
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn source_normalization_and_strict_parsing() {
        assert_eq!(get_role("user"), Role::User);
        assert_eq!(get_role(" Human "), Role::User);
        assert_eq!(get_role("SYSTEM"), Role::System);
        assert_eq!(get_role("developer"), Role::System);
        assert_eq!(get_role("assistant"), Role::Agent);
        assert_eq!(get_role("model"), Role::Agent);
        assert_eq!(get_role("agent"), Role::Agent);
        assert_eq!(get_role(""), Role::Unknown);
        assert_eq!(get_role("tool"), Role::Unknown);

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
}
