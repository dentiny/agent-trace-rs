//! Normalizer for Claude Code (`~/.claude/projects/**/*.jsonl`) session transcripts.

use serde_json::Value;

use crate::atif::AtifSource;
use crate::error::Result;
use crate::normalizer::generic::normalize_generic_object;
use crate::normalizer::json_helpers::{
    get_f64, get_first_str, get_str, parse_content_blocks, parse_json_object, parse_token_metrics,
};
use crate::normalizer::TraceNormalizer;
use crate::session::{NormalizedStep, ParsedLine, SessionMetadata};

/// Canonical harness identifier for Claude Code traces.
pub const CLAUDE_CODE_HARNESS: &str = "claude-code";

/// Normalizer for Claude Code JSONL transcripts.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClaudeCodeNormalizer;

impl TraceNormalizer for ClaudeCodeNormalizer {
    fn name(&self) -> &'static str {
        CLAUDE_CODE_HARNESS
    }

    fn parse_line(&self, line: &str) -> Result<ParsedLine> {
        let mut root = parse_json_object(line)?;
        let entry_type = get_str(&root, "type").unwrap_or("").to_owned();

        if matches!(
            entry_type.as_str(),
            "progress" | "file-history-snapshot" | "queue-operation"
        ) {
            return Ok(ParsedLine::default());
        }

        let timestamp = get_str(&root, "timestamp").map(str::to_owned);

        if entry_type == "summary" {
            let meta = SessionMetadata {
                session_id: get_str(&root, "sessionId").map(str::to_owned),
                title: get_str(&root, "summary").map(str::to_owned),
                first_event_ts: timestamp.clone(),
                last_event_ts: timestamp,
                ..SessionMetadata::default()
            };
            return Ok(ParsedLine {
                steps: Vec::new(),
                metadata: (!meta.is_empty()).then_some(meta),
            });
        }

        let cost_usd = get_f64(&root, "costUSD").or_else(|| get_f64(&root, "cost_usd"));
        let Some(Value::Object(mut msg)) = root.remove("message") else {
            return Ok(normalize_generic_object(root));
        };

        let role = get_str(&msg, "role").unwrap_or(&entry_type);
        let mut step = NormalizedStep {
            timestamp: timestamp.clone(),
            source: AtifSource::normalize(role),
            model_name: get_str(&msg, "model").map(str::to_owned),
            ..NormalizedStep::default()
        };

        if let Some(content) = msg.get_mut("content") {
            parse_content_blocks(content, &mut step);
        }
        if let Some(usage) = msg.get("usage") {
            parse_token_metrics(usage, &mut step.metrics);
        }
        if let Some(cost_usd) = cost_usd {
            step.metrics.cost_usd = Some(cost_usd);
        }

        let meta = SessionMetadata {
            session_id: get_str(&root, "sessionId").map(str::to_owned),
            workspace_uri: get_str(&root, "cwd").map(str::to_owned),
            git_branch: get_first_str(&root, &["gitBranch", "git_branch"]).map(str::to_owned),
            parent_session_id: get_first_str(&root, &["parentSessionId", "parent_session_id"])
                .map(str::to_owned),
            model_name: step.model_name.clone(),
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
