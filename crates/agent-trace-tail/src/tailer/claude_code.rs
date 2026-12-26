//! Claude Code trace discovery and incremental JSONL tailer (`~/.claude/projects`).

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::fs_utils::default_session_id;
use crate::tailer::jsonl::{
    discover_single_jsonl_file, read_single_file_delta, walk_jsonl_dir, JsonlDiscoveryHooks,
};
use crate::tailer::TraceTailer;
use crate::types::{DiscoveredTraceStream, FileWatermarkState, ReadOptions, TraceDeltaBatch};

/// Tailer for Claude Code JSONL transcripts under `~/.claude/projects`.
#[derive(Debug, Default, Clone, Copy)]
pub struct ClaudeCodeTailer;

impl JsonlDiscoveryHooks for ClaudeCodeTailer {
    fn harness_name(&self) -> &'static str {
        "claude-code"
    }

    fn extract_session_id(&self, file_path: &Path, rel_parts: &[String]) -> String {
        // Subagent transcripts live at `<project>/<parent_session>/subagents/<agent>.jsonl`
        // and belong to `<parent_session>`.
        if rel_parts.len() >= 3 && rel_parts[rel_parts.len() - 2] == "subagents" {
            return rel_parts[rel_parts.len() - 3].clone();
        }
        default_session_id(file_path, rel_parts)
    }
}

impl TraceTailer for ClaudeCodeTailer {
    fn name(&self) -> &'static str {
        "claude-code"
    }

    fn default_root(&self, home_dir: &Path) -> Option<PathBuf> {
        Some(home_dir.join(".claude").join("projects"))
    }

    fn discover(
        &self,
        root_dir: &Path,
        default_layout: bool,
        out: &mut Vec<DiscoveredTraceStream>,
    ) -> Result<()> {
        walk_jsonl_dir(self, root_dir, default_layout, out)
    }

    fn discover_file(&self, file_path: &Path, out: &mut Vec<DiscoveredTraceStream>) -> Result<()> {
        discover_single_jsonl_file(self, file_path, out)
    }

    fn read_delta(
        &self,
        stream: &DiscoveredTraceStream,
        existing: Option<&FileWatermarkState>,
        batch: &mut TraceDeltaBatch,
    ) -> Result<()> {
        read_single_file_delta(stream, existing, None, batch)
    }

    fn read_delta_with_options(
        &self,
        stream: &DiscoveredTraceStream,
        existing: Option<&FileWatermarkState>,
        options: &ReadOptions,
        batch: &mut TraceDeltaBatch,
    ) -> Result<()> {
        read_single_file_delta(stream, existing, options.max_bytes_per_stream, batch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extract_session_id_maps_subagents_to_parent_session() {
        let tailer = ClaudeCodeTailer;

        let main_parts = vec!["my-proj".to_owned(), "sess-abc.jsonl".to_owned()];
        assert_eq!(
            tailer.extract_session_id(Path::new("sess-abc.jsonl"), &main_parts),
            "sess-abc"
        );

        let subagent_parts = vec![
            "my-proj".to_owned(),
            "sess-abc".to_owned(),
            "subagents".to_owned(),
            "agent-1.jsonl".to_owned(),
        ];
        assert_eq!(
            tailer.extract_session_id(Path::new("agent-1.jsonl"), &subagent_parts),
            "sess-abc"
        );
    }
}
