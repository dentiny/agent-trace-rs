//! Generic JSONL normalizer supporting native ATIF-v1.8 and common chat-style JSONL records.

use serde_json::{Map, Value};

use crate::atif::{AtifObservationResult, AtifSource, AtifToolCall};
use crate::error::Result;
use crate::normalizer::json_helpers::{
    append_opt_text_line, append_text_line, extract_text_content, get_first_str, get_str,
    metadata_from_step, parse_content_blocks, parse_json_object, parse_token_metrics,
};
use crate::normalizer::TraceNormalizer;
use crate::session::{NormalizedStep, ParsedLine};

/// Best-effort normalizer for native ATIF-v1.8 JSONL and generic chat-style JSONL logs.
#[derive(Debug, Clone)]
pub struct GenericJsonlNormalizer {
    harness_name: String,
}

impl GenericJsonlNormalizer {
    /// Create a generic JSONL normalizer tagged with `harness_name`.
    pub fn new(harness_name: impl Into<String>) -> Self {
        Self {
            harness_name: harness_name.into(),
        }
    }
}

impl TraceNormalizer for GenericJsonlNormalizer {
    fn name(&self) -> &str {
        &self.harness_name
    }

    fn parse_line(&self, line: &str) -> Result<ParsedLine> {
        let root = parse_json_object(line)?;
        Ok(normalize_generic_object(root))
    }
}

/// Normalize an already-parsed JSON object using generic ATIF / chat-JSONL heuristics.
pub(crate) fn normalize_generic_object(mut root: Map<String, Value>) -> ParsedLine {
    let mut step = NormalizedStep {
        timestamp: get_str(&root, "timestamp").map(str::to_owned),
        source: AtifSource::normalize(
            get_first_str(&root, &["source", "role", "type", "event"]).unwrap_or(""),
        ),
        model_name: get_first_str(&root, &["model_name", "model"]).map(str::to_owned),
        ..NormalizedStep::default()
    };

    if let Some(msg) = root.get_mut("message") {
        if let Some(msg_obj) = msg.as_object_mut() {
            if step.model_name.is_none() {
                step.model_name = get_str(msg_obj, "model").map(str::to_owned);
            }
            if let Some(content) = msg_obj.get_mut("content") {
                parse_content_blocks(content, &mut step);
            }
            if let Some(usage) = msg_obj.get("usage") {
                parse_token_metrics(usage, &mut step.metrics);
            }
        } else {
            parse_content_blocks(msg, &mut step);
        }
    }

    if let Some(content) = root.get_mut("content") {
        parse_content_blocks(content, &mut step);
    }
    if let Some(text) = get_str(&root, "text") {
        append_text_line(&mut step.message, text);
    }
    if let Some(reasoning) = get_first_str(&root, &["reasoning_content", "thinking", "reasoning"]) {
        append_opt_text_line(&mut step.reasoning_content, reasoning);
    }

    if let Some(tool_calls) = root.get_mut("tool_calls").and_then(Value::as_array_mut) {
        for item in tool_calls {
            let Some(obj) = item.as_object_mut() else {
                continue;
            };
            let call_id = get_first_str(obj, &["tool_call_id", "id"])
                .unwrap_or("")
                .to_owned();
            let func_name = get_first_str(obj, &["function_name", "name"])
                .unwrap_or("")
                .to_owned();
            let args = obj.remove("arguments").or_else(|| obj.remove("input"));
            step.tool_calls
                .push(AtifToolCall::from_arguments_value(call_id, func_name, args));
        }
    }

    if let Some(obs) = root.get("observation") {
        let results = obs
            .as_object()
            .and_then(|obj| obj.get("results"))
            .unwrap_or(obs);
        if let Some(items) = results.as_array() {
            for item in items {
                let Some(obj) = item.as_object() else {
                    continue;
                };
                let source_call_id = get_str(obj, "source_call_id").unwrap_or("").to_owned();
                let content = obj
                    .get("content")
                    .map_or_else(String::new, extract_text_content);
                step.observations.push(AtifObservationResult {
                    source_call_id,
                    content,
                });
            }
        }
    }

    if let Some(metrics) = root.get("metrics") {
        parse_token_metrics(metrics, &mut step.metrics);
    }
    if let Some(usage) = root.get("usage") {
        parse_token_metrics(usage, &mut step.metrics);
    }

    let metadata = metadata_from_step(&step);

    let has_content = !step.message.is_empty()
        || step
            .reasoning_content
            .as_deref()
            .is_some_and(|s| !s.is_empty())
        || !step.tool_calls.is_empty()
        || !step.observations.is_empty()
        || !step.metrics.is_empty();

    if has_content {
        if let Some(Value::Object(extra)) = root.remove("extra") {
            if !extra.is_empty() {
                step.extra = Some(extra);
            }
        }
    } else {
        step.extra = Some(root);
    }

    ParsedLine {
        steps: vec![step],
        metadata,
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn normalizes_native_atif_step_record() {
        let norm = GenericJsonlNormalizer::new("custom");
        let line = r#"{"timestamp":"2026-12-25T10:00:00Z","source":"agent","model_name":"m1","message":"done","reasoning_content":"why","tool_calls":[{"tool_call_id":"tc1","function_name":"sh","arguments":{"cmd":"pwd"}}],"observation":{"results":[{"source_call_id":"tc1","content":"/tmp"}]},"metrics":{"prompt_tokens":12,"completion_tokens":3},"extra":{"tag":"v1"}}"#;

        let parsed = norm.parse_line(line).unwrap();
        assert_eq!(parsed.steps.len(), 1);
        let step = &parsed.steps[0];
        assert_eq!(step.source, AtifSource::Agent);
        assert_eq!(step.model_name.as_deref(), Some("m1"));
        assert_eq!(step.message, "done");
        assert_eq!(step.reasoning_content.as_deref(), Some("why"));
        assert_eq!(step.tool_calls.len(), 1);
        assert_eq!(step.tool_calls[0].arguments.get("cmd"), Some(&json!("pwd")));
        assert_eq!(step.observations.len(), 1);
        assert_eq!(step.observations[0].content, "/tmp");
        assert_eq!(step.metrics.input_tokens, Some(12));
        assert_eq!(step.metrics.output_tokens, Some(3));
        assert_eq!(step.extra.as_ref().unwrap().get("tag"), Some(&json!("v1")));

        let meta = parsed.metadata.as_ref().unwrap();
        assert_eq!(meta.model_name.as_deref(), Some("m1"));
        assert_eq!(meta.first_event_ts.as_deref(), Some("2026-12-25T10:00:00Z"));
    }

    #[test]
    fn normalizes_nested_message_object_and_preserves_unrecognized_records_in_extra() {
        let norm = GenericJsonlNormalizer::new("grok-bot");
        let nested = r#"{"role":"assistant","message":{"model":"grok-4","content":[{"type":"thinking","text":"plan"},{"type":"text","text":"hi"}],"usage":{"input_tokens":7,"output_tokens":2}}}"#;
        let parsed = norm.parse_line(nested).unwrap();
        let step = &parsed.steps[0];
        assert_eq!(step.source, AtifSource::Agent);
        assert_eq!(step.model_name.as_deref(), Some("grok-4"));
        assert_eq!(step.reasoning_content.as_deref(), Some("plan"));
        assert_eq!(step.message, "hi");
        assert_eq!(step.metrics.input_tokens, Some(7));

        let unknown = norm.parse_line(r#"{"step":1,"custom_flag":true}"#).unwrap();
        let fallback = &unknown.steps[0];
        assert_eq!(fallback.source, AtifSource::Agent);
        assert!(fallback.message.is_empty());
        assert_eq!(
            fallback.extra.as_ref().unwrap().get("custom_flag"),
            Some(&json!(true))
        );
    }

    #[test]
    fn rejects_malformed_or_non_object_json_lines() {
        let norm = GenericJsonlNormalizer::new("custom");
        assert!(norm.parse_line("{bad json").is_err());
        assert!(norm.parse_line("[1, 2, 3]").is_err());
        assert!(norm.parse_line("\"plain string\"").is_err());
    }
}
