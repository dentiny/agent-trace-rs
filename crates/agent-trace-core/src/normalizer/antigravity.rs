//! Normalizer for Gemini / Antigravity (`~/.gemini/antigravity/**/chunks/transcript_full/*.jsonl`)
//! session transcripts.

use serde_json::{Map, Value};

use crate::atif::{AtifObservationResult, AtifSource, AtifToolCall};
use crate::error::Result;
use crate::normalizer::generic::normalize_generic_object;
use crate::normalizer::json_helpers::{
    append_opt_text_line, append_text_line, extract_text_content, get_first_str, get_str,
    metadata_from_step, parse_json_object, parse_token_metrics,
};
use crate::normalizer::TraceNormalizer;
use crate::session::{NormalizedStep, ParsedLine};

/// Canonical harness identifier for Antigravity traces.
pub const ANTIGRAVITY_HARNESS: &str = "antigravity";

/// Normalizer for Gemini / Antigravity JSONL transcripts.
#[derive(Debug, Default, Clone, Copy)]
pub struct AntigravityNormalizer;

impl TraceNormalizer for AntigravityNormalizer {
    fn name(&self) -> &'static str {
        ANTIGRAVITY_HARNESS
    }

    fn parse_line(&self, line: &str) -> Result<ParsedLine> {
        let mut root = parse_json_object(line)?;
        let has_top_parts = root.get("parts").is_some_and(Value::is_array);
        let has_nested_parts = root
            .get("content")
            .and_then(Value::as_object)
            .and_then(|c| c.get("parts"))
            .is_some_and(Value::is_array);

        if !has_top_parts && !has_nested_parts {
            return Ok(normalize_generic_object(root));
        }

        let raw_role = get_str(&root, "role")
            .or_else(|| {
                root.get("content")
                    .and_then(Value::as_object)
                    .and_then(|c| get_str(c, "role"))
            })
            .unwrap_or("");

        let mut step = NormalizedStep {
            timestamp: get_str(&root, "timestamp").map(str::to_owned),
            source: AtifSource::normalize(raw_role),
            model_name: get_first_str(&root, &["model", "modelVersion"]).map(str::to_owned),
            ..NormalizedStep::default()
        };

        if let Some(usage) = root
            .get("usageMetadata")
            .or_else(|| root.get("usage"))
            .or_else(|| root.get("metrics"))
        {
            parse_token_metrics(usage, &mut step.metrics);
        }

        let parts = if has_top_parts {
            root.get_mut("parts").and_then(Value::as_array_mut)
        } else {
            root.get_mut("content")
                .and_then(Value::as_object_mut)
                .and_then(|c| c.get_mut("parts"))
                .and_then(Value::as_array_mut)
        };
        if let Some(parts) = parts {
            for part in parts {
                if let Some(part_obj) = part.as_object_mut() {
                    parse_gemini_part(part_obj, &mut step);
                }
            }
        }

        let metadata = metadata_from_step(&step);
        Ok(ParsedLine {
            steps: vec![step],
            metadata,
        })
    }
}

fn parse_gemini_part(part: &mut Map<String, Value>, step: &mut NormalizedStep) {
    let is_thought = part
        .get("thought")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if let Some(text) = get_str(part, "text") {
        if is_thought {
            append_opt_text_line(&mut step.reasoning_content, text);
        } else {
            append_text_line(&mut step.message, text);
        }
    }

    if let Some(fc) = part.get_mut("functionCall").and_then(Value::as_object_mut) {
        let call_id = get_str(fc, "id").unwrap_or("").to_owned();
        let name = get_str(fc, "name").unwrap_or("").to_owned();
        let call = AtifToolCall::from_arguments_value(call_id, name, fc.remove("args"));
        step.tool_calls.push(call);
    }

    if let Some(fr) = part.get("functionResponse").and_then(Value::as_object) {
        let source_call_id = get_first_str(fr, &["id", "name"]).unwrap_or("").to_owned();
        let content = fr
            .get("response")
            .map_or_else(String::new, extract_text_content);
        step.observations.push(AtifObservationResult {
            source_call_id,
            content,
        });
    }
}
