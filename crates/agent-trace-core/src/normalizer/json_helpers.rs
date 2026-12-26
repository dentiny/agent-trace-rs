//! Shared JSON field, content-block, and multi-vendor token usage parsing helpers.

use serde_json::{Map, Value};

use crate::atif::{AtifMetrics, AtifObservationResult, AtifToolCall};
use crate::error::{Result, TraceError};
use crate::session::{NormalizedStep, SessionMetadata};

/// Parse a raw JSONL line and ensure the root value is a JSON object.
pub(crate) fn parse_json_object(line: &str) -> Result<Map<String, Value>> {
    match serde_json::from_str::<Value>(line)? {
        Value::Object(map) => Ok(map),
        _ => Err(TraceError::MalformedLine(
            "expected top-level JSON object".to_owned(),
        )),
    }
}

/// Return a non-empty string field from `obj`.
pub(crate) fn get_str<'a>(obj: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    obj.get(key)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
}

/// Return the first non-empty string field matching any key in `keys`.
pub(crate) fn get_first_str<'a>(obj: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a str> {
    keys.iter().find_map(|key| get_str(obj, key))
}

/// Return the first `i64` field matching any key in `keys`.
pub(crate) fn get_first_i64(obj: &Map<String, Value>, keys: &[&str]) -> Option<i64> {
    keys.iter()
        .find_map(|key| obj.get(*key).and_then(Value::as_i64))
}

/// Return a numeric field as `f64`.
pub(crate) fn get_f64(obj: &Map<String, Value>, key: &str) -> Option<f64> {
    obj.get(key).and_then(Value::as_f64)
}

/// Append `text` onto `target`, separated by `\n` when `target` is non-empty.
pub(crate) fn append_text_line(target: &mut String, text: &str) {
    if text.is_empty() {
        return;
    }
    if !target.is_empty() {
        target.push('\n');
    }
    target.push_str(text);
}

/// Append `text` onto an optional `String`, initializing it when needed.
pub(crate) fn append_opt_text_line(target: &mut Option<String>, text: &str) {
    if text.is_empty() {
        return;
    }
    let buf = target.get_or_insert_with(String::new);
    append_text_line(buf, text);
}

/// Extract plain text from a string, array of text blocks, or JSON object.
pub(crate) fn extract_text_content(val: &Value) -> String {
    match val {
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut combined = String::new();
            for item in items {
                match item {
                    Value::String(s) => append_text_line(&mut combined, s),
                    Value::Object(obj) => {
                        if let Some(text) = get_str(obj, "text") {
                            append_text_line(&mut combined, text);
                        }
                    }
                    _ => {}
                }
            }
            combined
        }
        Value::Object(obj) => get_str(obj, "text").map_or_else(|| val.to_string(), str::to_owned),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}

/// Parse Anthropic/OpenAI/Claude/Cursor-style content (string or array of
/// `text`/`input_text`/`output_text`/`thinking`/`reasoning`/`tool_use`/`tool_result` blocks).
pub(crate) fn parse_content_blocks(val: &mut Value, step: &mut NormalizedStep) {
    match val {
        Value::String(s) => append_text_line(&mut step.message, s),
        Value::Array(blocks) => {
            for block in blocks {
                match block {
                    Value::String(s) => append_text_line(&mut step.message, s),
                    Value::Object(obj) => parse_single_content_block(obj, step),
                    _ => {}
                }
            }
        }
        _ => {}
    }
}

fn parse_single_content_block(block: &mut Map<String, Value>, step: &mut NormalizedStep) {
    let block_type = get_str(block, "type").unwrap_or("");
    match block_type {
        "" | "text" | "input_text" | "output_text" => {
            if let Some(text) = get_str(block, "text") {
                append_text_line(&mut step.message, text);
            }
        }
        "thinking" | "reasoning" => {
            if let Some(thinking) = get_first_str(block, &["thinking", "text"]) {
                append_opt_text_line(&mut step.reasoning_content, thinking);
            }
        }
        "tool_use" => {
            let call_id = get_str(block, "id").unwrap_or("").to_owned();
            let name = get_str(block, "name").unwrap_or("").to_owned();
            let call = AtifToolCall::from_arguments_value(call_id, name, block.remove("input"));
            step.tool_calls.push(call);
        }
        "tool_result" => {
            let source_call_id = get_str(block, "tool_use_id").unwrap_or("").to_owned();
            let content = block
                .get("content")
                .map_or_else(String::new, extract_text_content);
            step.observations.push(AtifObservationResult {
                source_call_id,
                content,
            });
        }
        _ => {}
    }
}

/// Populate `metrics` from `OpenAI`, Anthropic, Codex, Gemini, or ATIF usage objects.
pub(crate) fn parse_token_metrics(val: &Value, metrics: &mut AtifMetrics) {
    let Some(obj) = val.as_object() else {
        return;
    };
    if let Some(v) = get_first_i64(obj, &["prompt_tokens", "input_tokens", "promptTokenCount"]) {
        metrics.input_tokens = Some(v);
    }
    if let Some(v) = get_first_i64(
        obj,
        &[
            "cached_tokens",
            "cached_input_tokens",
            "cache_read_input_tokens",
            "cachedContentTokenCount",
        ],
    ) {
        metrics.cached_tokens = Some(v);
    }
    if let Some(v) = get_first_i64(
        obj,
        &["completion_tokens", "output_tokens", "candidatesTokenCount"],
    ) {
        metrics.output_tokens = Some(v);
    }
    if let Some(cost) = get_f64(obj, "cost_usd") {
        metrics.cost_usd = Some(cost);
    }
}

/// Derive a [`SessionMetadata`] update from a step's timestamp and model name, if any.
pub(crate) fn metadata_from_step(step: &NormalizedStep) -> Option<SessionMetadata> {
    let meta = SessionMetadata {
        model_name: step.model_name.clone(),
        first_event_ts: step.timestamp.clone(),
        last_event_ts: step.timestamp.clone(),
        ..SessionMetadata::default()
    };
    (!meta.is_empty()).then_some(meta)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn parse_content_blocks_handles_text_thinking_tool_use_and_tool_result() {
        let mut step = NormalizedStep::default();
        let mut blocks = json!([
            {"type": "thinking", "thinking": "first plan"},
            {"type": "text", "text": "hello"},
            {"type": "output_text", "text": "world"},
            {"type": "tool_use", "id": "tu_1", "name": "Read", "input": {"path": "a.rs"}},
            {"type": "tool_result", "tool_use_id": "tu_1", "content": [{"text": "file body"}]}
        ]);
        parse_content_blocks(&mut blocks, &mut step);

        assert_eq!(step.reasoning_content.as_deref(), Some("first plan"));
        assert_eq!(step.message, "hello\nworld");
        assert_eq!(step.tool_calls.len(), 1);
        assert_eq!(step.tool_calls[0].tool_call_id, "tu_1");
        assert_eq!(step.tool_calls[0].function_name, "Read");
        assert_eq!(
            step.tool_calls[0].arguments.get("path"),
            Some(&json!("a.rs"))
        );
        assert_eq!(step.observations.len(), 1);
        assert_eq!(step.observations[0].source_call_id, "tu_1");
        assert_eq!(step.observations[0].content, "file body");
    }

    #[test]
    fn parse_token_metrics_supports_all_vendor_dialects() {
        let mut openai = AtifMetrics::default();
        parse_token_metrics(
            &json!({"prompt_tokens": 10, "cached_tokens": 4, "completion_tokens": 6, "cost_usd": 0.02}),
            &mut openai,
        );
        assert_eq!(openai.input_tokens, Some(10));
        assert_eq!(openai.cached_tokens, Some(4));
        assert_eq!(openai.output_tokens, Some(6));
        assert_eq!(openai.cost_usd, Some(0.02));

        let mut anthropic = AtifMetrics::default();
        parse_token_metrics(
            &json!({"input_tokens": 100, "cache_read_input_tokens": 40, "output_tokens": 25}),
            &mut anthropic,
        );
        assert_eq!(anthropic.input_tokens, Some(100));
        assert_eq!(anthropic.cached_tokens, Some(40));
        assert_eq!(anthropic.output_tokens, Some(25));

        let mut gemini = AtifMetrics::default();
        parse_token_metrics(
            &json!({"promptTokenCount": 50, "cachedContentTokenCount": 15, "candidatesTokenCount": 12}),
            &mut gemini,
        );
        assert_eq!(gemini.input_tokens, Some(50));
        assert_eq!(gemini.cached_tokens, Some(15));
        assert_eq!(gemini.output_tokens, Some(12));
    }
}
