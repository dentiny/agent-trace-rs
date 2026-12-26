//! Normalizer for Cursor (`~/.cursor/projects/**/agent-transcripts/**/*.jsonl`)
//! agent transcripts.

use serde_json::Value;

use crate::atif::AtifSource;
use crate::error::Result;
use crate::normalizer::generic::normalize_generic_object;
use crate::normalizer::json_helpers::{
    get_first_str, get_str, parse_content_blocks, parse_json_object, parse_token_metrics,
};
use crate::normalizer::TraceNormalizer;
use crate::session::{NormalizedStep, ParsedLine, SessionMetadata};

/// Canonical harness identifier for Cursor agent transcripts.
pub const CURSOR_HARNESS: &str = "cursor";

/// Normalizer for Cursor JSONL agent transcripts.
#[derive(Debug, Default, Clone, Copy)]
pub struct CursorNormalizer;

impl TraceNormalizer for CursorNormalizer {
    fn name(&self) -> &'static str {
        CURSOR_HARNESS
    }

    fn parse_line(&self, line: &str) -> Result<ParsedLine> {
        let mut root = parse_json_object(line)?;
        if !root.get("message").is_some_and(Value::is_object) {
            return Ok(normalize_generic_object(root));
        }
        let Some(Value::Object(mut msg)) = root.remove("message") else {
            unreachable!("checked is_object above");
        };

        let timestamp = get_str(&root, "timestamp").map(str::to_owned);
        let raw_role = get_str(&root, "role")
            .or_else(|| get_str(&msg, "role"))
            .or_else(|| get_str(&root, "type"))
            .unwrap_or("");

        let model_name = get_first_str(&msg, &["model", "model_name"])
            .or_else(|| get_first_str(&root, &["model", "model_name"]))
            .map(str::to_owned);

        let mut step = NormalizedStep {
            timestamp: timestamp.clone(),
            source: AtifSource::normalize(raw_role),
            model_name: model_name.clone(),
            ..NormalizedStep::default()
        };

        if let Some(content) = msg.get_mut("content") {
            parse_content_blocks(content, &mut step);
        }
        if let Some(usage) = msg.get("usage").or_else(|| root.get("usage")) {
            parse_token_metrics(usage, &mut step.metrics);
        }

        let meta = SessionMetadata {
            session_id: get_first_str(&root, &["sessionId", "session_id"]).map(str::to_owned),
            workspace_uri: get_first_str(&root, &["cwd", "workspace_uri", "workspace"])
                .map(str::to_owned),
            git_branch: get_first_str(&root, &["gitBranch", "git_branch"]).map(str::to_owned),
            title: get_str(&root, "title").map(str::to_owned),
            parent_session_id: get_first_str(&root, &["parentSessionId", "parent_session_id"])
                .map(str::to_owned),
            model_name,
            first_event_ts: timestamp.clone(),
            last_event_ts: timestamp,
            ..SessionMetadata::default()
        };

        Ok(ParsedLine {
            steps: vec![step],
            metadata: (!meta.is_empty()).then_some(meta),
        })
    }
}
