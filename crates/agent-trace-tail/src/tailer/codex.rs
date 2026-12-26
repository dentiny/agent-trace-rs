//! Codex trace discovery and incremental JSONL tailer (`~/.codex/sessions`).

use std::path::{Path, PathBuf};

use uuid::Uuid;

use crate::error::Result;
use crate::fs_utils::default_session_id;
use crate::tailer::jsonl::{
    discover_single_jsonl_file, read_single_file_delta, walk_jsonl_dir, JsonlDiscoveryHooks,
};
use crate::tailer::TraceTailer;
use crate::types::{DiscoveredTraceStream, FileWatermarkState, ReadOptions, TraceDeltaBatch};

/// Length of a standard hyphenated UUID string (`8-4-4-4-12`).
const UUID_HYPHENATED_LEN: usize = 36;

/// Tailer for Codex rollout JSONL transcripts under `~/.codex/sessions`.
#[derive(Debug, Default, Clone, Copy)]
pub struct CodexTailer;

impl JsonlDiscoveryHooks for CodexTailer {
    fn harness_name(&self) -> &'static str {
        "codex"
    }

    fn extract_session_id(&self, file_path: &Path, rel_parts: &[String]) -> String {
        let stem = default_session_id(file_path, rel_parts);
        // Rollout filenames end with a hyphenated UUID, e.g. `rollout-2026-03-20T10-00-00-<uuid>`.
        if let Some(start) = stem.len().checked_sub(UUID_HYPHENATED_LEN) {
            if stem.is_char_boundary(start) {
                let tail = &stem[start..];
                if Uuid::parse_str(tail).is_ok() {
                    return tail.to_owned();
                }
            }
        }
        stem
    }
}

impl TraceTailer for CodexTailer {
    fn name(&self) -> &'static str {
        "codex"
    }

    fn default_root(&self, home_dir: &Path) -> Option<PathBuf> {
        Some(home_dir.join(".codex").join("sessions"))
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
    fn extract_session_id_parses_trailing_uuid_or_falls_back_to_stem() {
        let tailer = CodexTailer;
        let uuid = "0195b3c4-1234-7abc-8def-0123456789ab";

        let rollout = vec![
            "2026".to_owned(),
            "03".to_owned(),
            format!("rollout-2026-03-20T10-00-00-{uuid}.jsonl"),
        ];
        assert_eq!(
            tailer.extract_session_id(Path::new(&rollout[2]), &rollout),
            uuid
        );

        let bare = vec![format!("{uuid}.jsonl")];
        assert_eq!(tailer.extract_session_id(Path::new(&bare[0]), &bare), uuid);

        let custom = vec!["adhoc-session.jsonl".to_owned()];
        assert_eq!(
            tailer.extract_session_id(Path::new("adhoc-session.jsonl"), &custom),
            "adhoc-session"
        );

        // Multi-byte UTF-8 stem longer than 36 bytes whose byte offset falls inside a char.
        let utf8 = vec!["会话记录会话记录会话记录会话记录会话记录.jsonl".to_owned()];
        assert_eq!(
            tailer.extract_session_id(Path::new(&utf8[0]), &utf8),
            "会话记录会话记录会话记录会话记录会话记录"
        );
    }
}
