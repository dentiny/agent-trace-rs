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
    fn name(&self) -> &str {
        CLAUDE_CODE_HARNESS
    }

    fn parse_line(&self, line: &str) -> Result<ParsedLine> {
        let root = parse_json_object(line)?;
        let entry_type = get_str(&root, "type").unwrap_or("");

        if matches!(
            entry_type,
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

        let Some(msg) = root.get("message").and_then(Value::as_object) else {
            return Ok(normalize_generic_object(root));
        };

        let role = get_str(msg, "role").unwrap_or(entry_type);
        let mut step = NormalizedStep {
            timestamp: timestamp.clone(),
            source: AtifSource::normalize(role),
            model_name: get_str(msg, "model").map(str::to_owned),
            ..NormalizedStep::default()
        };

        if let Some(content) = msg.get("content") {
            parse_content_blocks(content, &mut step);
        }
        if let Some(usage) = msg.get("usage") {
            parse_token_metrics(usage, &mut step.metrics);
        }
        if let Some(cost_usd) = get_f64(&root, "costUSD").or_else(|| get_f64(&root, "cost_usd")) {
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

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::atif::serialize_tool_calls_json;

    #[test]
    fn normalizes_assistant_thinking_text_tool_use_and_skips_progress_noise() {
        let norm = ClaudeCodeNormalizer;
        let session = norm.parse_lines(
            "claude_real",
            [
                r#"{"type":"progress","timestamp":"2026-12-25T11:00:00Z","data":{}}"#,
                r#"{"type":"file-history-snapshot","messageId":"m1","snapshot":{}}"#,
                r#"{"type":"summary","timestamp":"2026-12-25T11:00:00Z","summary":"Refactor parser"}"#,
                r#"{"type":"assistant","timestamp":"2026-12-25T11:00:01Z","sessionId":"sess-cc-1","cwd":"/repo","gitBranch":"feat/core","costUSD":0.015,"message":{"role":"assistant","model":"claude-sonnet-4","content":[{"type":"thinking","thinking":"plan"},{"type":"text","text":"running"},{"type":"tool_use","id":"tu_1","name":"Read","input":{"path":"a.cpp"}}],"usage":{"input_tokens":100,"cache_read_input_tokens":40,"output_tokens":25}}}"#,
            ],
        );

        session.trajectory.validate().unwrap();
        assert_eq!(session.skipped_malformed_lines, 0);
        assert_eq!(session.trajectory.steps.len(), 1);

        let step = &session.trajectory.steps[0];
        assert_eq!(step.source, AtifSource::Agent);
        assert_eq!(step.model_name.as_deref(), Some("claude-sonnet-4"));
        assert_eq!(step.message, "running");
        assert_eq!(step.reasoning_content.as_deref(), Some("plan"));
        assert_eq!(
            serialize_tool_calls_json(&step.tool_calls)
                .unwrap()
                .as_deref(),
            Some(
                r#"[{"tool_call_id":"tu_1","function_name":"Read","arguments":{"path":"a.cpp"}}]"#
            )
        );

        let metrics = step.metrics.as_ref().unwrap();
        assert_eq!(metrics.input_tokens, Some(100));
        assert_eq!(metrics.cached_tokens, Some(40));
        assert_eq!(metrics.output_tokens, Some(25));
        assert_eq!(metrics.cost_usd, Some(0.015));

        assert_eq!(session.metadata.session_id.as_deref(), Some("sess-cc-1"));
        assert_eq!(session.metadata.title.as_deref(), Some("Refactor parser"));
        assert_eq!(session.metadata.workspace_uri.as_deref(), Some("/repo"));
        assert_eq!(session.metadata.git_branch.as_deref(), Some("feat/core"));
    }

    #[test]
    fn normalizes_user_tool_result_turn_and_simple_fallback_record() {
        let norm = ClaudeCodeNormalizer;
        let tool_res_line = r#"{"type":"user","timestamp":"2026-12-25T11:00:02Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"tu_1","content":"ok"}]}}"#;
        let parsed = norm.parse_line(tool_res_line).unwrap();
        assert_eq!(parsed.steps.len(), 1);
        assert_eq!(parsed.steps[0].source, AtifSource::User);
        assert_eq!(parsed.steps[0].observations.len(), 1);
        assert_eq!(parsed.steps[0].observations[0].source_call_id, "tu_1");
        assert_eq!(parsed.steps[0].observations[0].content, "ok");

        let simple = norm.parse_line(r#"{"type":"user","text":"hi"}"#).unwrap();
        assert_eq!(simple.steps.len(), 1);
        assert_eq!(simple.steps[0].source, AtifSource::User);
        assert_eq!(simple.steps[0].message, "hi");
        assert_eq!(
            serde_json::to_value(simple.steps[0].to_atif_step(1)).unwrap()["message"],
            json!("hi")
        );
    }
}
