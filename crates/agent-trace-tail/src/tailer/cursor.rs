//! Cursor trace discovery and incremental JSONL tailer (`~/.cursor/projects`).

use std::path::{Path, PathBuf};

use crate::error::Result;
use crate::fs_utils::{default_session_id, strip_jsonl_suffix};
use crate::tailer::jsonl::{
    discover_single_jsonl_file, read_single_file_delta, walk_jsonl_dir, JsonlDiscoveryHooks,
};
use crate::tailer::TraceTailer;
use crate::types::{DiscoveredTraceStream, FileWatermarkState, ReadOptions, TraceDeltaBatch};

const AGENT_TRANSCRIPTS_DIR: &str = "agent-transcripts";

/// Tailer for Cursor agent JSONL transcripts under `~/.cursor/projects/*/agent-transcripts`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CursorTailer;

impl JsonlDiscoveryHooks for CursorTailer {
    fn harness_name(&self) -> &'static str {
        "cursor"
    }

    fn should_include_file(&self, rel_parts: &[String], default_layout: bool) -> bool {
        if !default_layout {
            return true;
        }
        rel_parts.iter().any(|part| part == AGENT_TRANSCRIPTS_DIR)
    }

    fn extract_session_id(&self, file_path: &Path, rel_parts: &[String]) -> String {
        for pair in rel_parts.windows(2) {
            if pair[0] == AGENT_TRANSCRIPTS_DIR {
                return strip_jsonl_suffix(&pair[1]).to_owned();
            }
        }
        default_session_id(file_path, rel_parts)
    }
}

impl TraceTailer for CursorTailer {
    fn name(&self) -> &'static str {
        "cursor"
    }

    fn default_root(&self, home_dir: &Path) -> Option<PathBuf> {
        Some(home_dir.join(".cursor").join("projects"))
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
    fn should_include_file_filters_default_layout_to_agent_transcripts() {
        let tailer = CursorTailer;

        let transcript = vec![
            "proj-a".to_owned(),
            "agent-transcripts".to_owned(),
            "sess-1.jsonl".to_owned(),
        ];
        let other = vec![
            "proj-a".to_owned(),
            "terminals".to_owned(),
            "term-1.jsonl".to_owned(),
        ];

        assert!(tailer.should_include_file(&transcript, true));
        assert!(!tailer.should_include_file(&other, true));
        assert!(tailer.should_include_file(&other, false));
    }

    #[test]
    fn extract_session_id_handles_flat_and_nested_agent_transcripts() {
        let tailer = CursorTailer;

        let flat = vec![
            "proj-a".to_owned(),
            "agent-transcripts".to_owned(),
            "sess-flat.jsonl".to_owned(),
        ];
        assert_eq!(
            tailer.extract_session_id(Path::new("sess-flat.jsonl"), &flat),
            "sess-flat"
        );

        let nested = vec![
            "proj-a".to_owned(),
            "agent-transcripts".to_owned(),
            "sess-nested".to_owned(),
            "subagents".to_owned(),
            "worker-1.jsonl".to_owned(),
        ];
        assert_eq!(
            tailer.extract_session_id(Path::new("worker-1.jsonl"), &nested),
            "sess-nested"
        );

        let explicit = vec!["custom-session.jsonl".to_owned()];
        assert_eq!(
            tailer.extract_session_id(Path::new("custom-session.jsonl"), &explicit),
            "custom-session"
        );
    }
}
