//! Normalizer for `OpenAI` Codex CLI (`~/.codex/sessions/**/rollout-*.jsonl`) transcripts.

use serde_json::{Map, Value};

use crate::atif::{AtifObservationResult, AtifSource, AtifToolCall};
use crate::error::Result;
use crate::normalizer::generic::normalize_generic_object;
use crate::normalizer::json_helpers::{
    append_opt_text_line, extract_text_content, get_str, parse_content_blocks, parse_json_object,
    parse_token_metrics,
};
use crate::normalizer::TraceNormalizer;
use crate::session::{NormalizedStep, ParsedLine, SessionMetadata};

/// Canonical harness identifier for Codex CLI traces.
pub const CODEX_HARNESS: &str = "codex";

/// Normalizer for Codex CLI JSONL rollout logs.
#[derive(Debug, Default, Clone, Copy)]
pub struct CodexNormalizer;

impl TraceNormalizer for CodexNormalizer {
    fn name(&self) -> &'static str {
        CODEX_HARNESS
    }

    fn parse_line(&self, line: &str) -> Result<ParsedLine> {
        let mut root = parse_json_object(line)?;
        let entry_type = get_str(&root, "type").unwrap_or("");
        if !matches!(
            entry_type,
            "session_meta" | "turn_context" | "event_msg" | "response_item"
        ) {
            return Ok(normalize_generic_object(root));
        }

        let is_payload_obj = root.get("payload").is_some_and(Value::is_object);
        if !is_payload_obj {
            return Ok(normalize_generic_object(root));
        }

        let timestamp = get_str(&root, "timestamp").map(str::to_owned);
        let entry_type = entry_type.to_owned();
        let Some(Value::Object(mut payload)) = root.remove("payload") else {
            unreachable!("checked is_object above");
        };

        match entry_type.as_str() {
            "session_meta" | "turn_context" => Ok(parse_session_meta(&payload, timestamp)),
            "event_msg" => Ok(parse_event_msg(&payload, timestamp)),
            "response_item" => Ok(parse_response_item(&mut payload, timestamp)),
            _ => unreachable!("matched above"),
        }
    }
}

fn parse_session_meta(payload: &Map<String, Value>, timestamp: Option<String>) -> ParsedLine {
    let git = payload.get("git").and_then(Value::as_object);
    let meta = SessionMetadata {
        session_id: get_str(payload, "id").map(str::to_owned),
        workspace_uri: get_str(payload, "cwd").map(str::to_owned),
        git_repo: git
            .and_then(|g| get_str(g, "repository_url"))
            .map(str::to_owned),
        git_branch: git.and_then(|g| get_str(g, "branch")).map(str::to_owned),
        model_provider: get_str(payload, "model_provider").map(str::to_owned),
        model_name: get_str(payload, "model").map(str::to_owned),
        first_event_ts: timestamp.clone(),
        last_event_ts: timestamp,
        ..SessionMetadata::default()
    };

    ParsedLine {
        steps: Vec::new(),
        metadata: (!meta.is_empty()).then_some(meta),
    }
}

fn parse_event_msg(payload: &Map<String, Value>, timestamp: Option<String>) -> ParsedLine {
    if get_str(payload, "type") != Some("token_count") {
        return ParsedLine::default();
    }

    let info = payload.get("info").and_then(Value::as_object);
    let usage = info.and_then(|i| {
        i.get("last_token_usage")
            .or_else(|| i.get("total_token_usage"))
    });

    let mut step = NormalizedStep {
        timestamp: timestamp.clone(),
        source: AtifSource::Agent,
        ..NormalizedStep::default()
    };
    if let Some(usage_val) = usage {
        parse_token_metrics(usage_val, &mut step.metrics);
    }
    if step.metrics.is_empty() {
        return ParsedLine::default();
    }

    ParsedLine {
        steps: vec![step],
        metadata: timestamp_metadata(timestamp),
    }
}

fn parse_response_item(payload: &mut Map<String, Value>, timestamp: Option<String>) -> ParsedLine {
    let item_type = get_str(payload, "type").unwrap_or("").to_owned();
    let mut step = NormalizedStep {
        timestamp: timestamp.clone(),
        source: AtifSource::Agent,
        ..NormalizedStep::default()
    };

    match item_type.as_str() {
        "message" => {
            step.source = AtifSource::normalize(get_str(payload, "role").unwrap_or(""));
            if let Some(content) = payload.get_mut("content") {
                parse_content_blocks(content, &mut step);
            }
        }
        "reasoning" => {
            if let Some(summary) = payload.get("summary").and_then(Value::as_array) {
                for item in summary {
                    if let Some(text) = item.as_object().and_then(|o| get_str(o, "text")) {
                        append_opt_text_line(&mut step.reasoning_content, text);
                    }
                }
            }
            if step.reasoning_content.as_deref().is_none_or(str::is_empty) {
                if let Some(content) = payload.get("content") {
                    append_opt_text_line(
                        &mut step.reasoning_content,
                        &extract_text_content(content),
                    );
                }
            }
        }
        "function_call" | "custom_tool_call" => {
            let call_id = get_str(payload, "call_id").unwrap_or("").to_owned();
            let name = get_str(payload, "name").unwrap_or("").to_owned();
            let args = payload
                .remove("arguments")
                .or_else(|| payload.remove("input"));
            step.tool_calls
                .push(AtifToolCall::from_arguments_value(call_id, name, args));
        }
        "function_call_output" | "custom_tool_call_output" => {
            let source_call_id = get_str(payload, "call_id").unwrap_or("").to_owned();
            let content = payload
                .get("output")
                .map_or_else(String::new, extract_text_content);
            step.observations.push(AtifObservationResult {
                source_call_id,
                content,
            });
        }
        _ => return ParsedLine::default(),
    }

    ParsedLine {
        steps: vec![step],
        metadata: timestamp_metadata(timestamp),
    }
}

fn timestamp_metadata(timestamp: Option<String>) -> Option<SessionMetadata> {
    let ts = timestamp.filter(|s| !s.is_empty())?;
    Some(SessionMetadata {
        first_event_ts: Some(ts.clone()),
        last_event_ts: Some(ts),
        ..SessionMetadata::default()
    })
}
