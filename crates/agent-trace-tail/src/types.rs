//! Core types for trace stream discovery, watermarks, and incremental JSONL deltas.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Number of leading bytes hashed (SHA-256) to detect in-place stream rewrites.
pub const TRACE_PREFIX_HASH_BYTES: usize = 4096;

/// File extension matched by JSONL trace harnesses.
pub const TRACE_JSONL_SUFFIX: &str = ".jsonl";

/// A coding-agent trace stream discovered on disk (a single `.jsonl` file or chunk directory).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveredTraceStream {
    /// Stable stream identifier (typically canonical path string).
    pub file_key: String,
    /// Harness identifier (e.g. `codex`, `claude-code`, `cursor`, `antigravity`).
    pub harness: String,
    /// Session identifier extracted from the stream layout.
    pub session_id: String,
    /// Canonical filesystem path to the file or chunk directory.
    pub path: PathBuf,
    /// Observed stream size in bytes.
    pub size_bytes: u64,
    /// Observed modification timestamp in Unix epoch nanoseconds.
    pub mtime_ns: i64,
}

/// Persisted watermark state enabling incremental, rewrite-aware delta reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileWatermarkState {
    /// Stable stream identifier matching [`DiscoveredTraceStream::file_key`].
    pub file_key: String,
    /// Harness identifier.
    pub harness: String,
    /// Session identifier.
    pub session_id: String,
    /// Monotonic rewrite generation (`>= 1`; incremented whenever a stream is rewritten/truncated).
    pub generation: u64,
    /// Byte offset acknowledged within the active file or active chunk.
    pub acked_offset: u64,
    /// Optional opaque harness-private cursor state (e.g. multi-chunk carry-over).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor_token: Option<String>,
    /// Hex-encoded SHA-256 of the first [`TRACE_PREFIX_HASH_BYTES`] bytes at last read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prefix_4k_sha256: Option<String>,
    /// Last observed modification timestamp in Unix epoch nanoseconds.
    pub last_mtime_ns: i64,
    /// Last observed total stream size in bytes.
    pub last_size: u64,
}

impl Default for FileWatermarkState {
    fn default() -> Self {
        Self {
            file_key: String::new(),
            harness: String::new(),
            session_id: String::new(),
            generation: 1,
            acked_offset: 0,
            cursor_token: None,
            prefix_4k_sha256: None,
            last_mtime_ns: 0,
            last_size: 0,
        }
    }
}

impl FileWatermarkState {
    /// Returns `true` when stat metadata is unchanged and the entire stream was acknowledged.
    pub const fn is_fully_acked_unchanged(&self, size_bytes: u64, mtime_ns: i64) -> bool {
        self.last_size == size_bytes
            && self.last_mtime_ns == mtime_ns
            && self.acked_offset == size_bytes
    }
}

/// A single newly-appended complete JSONL line read from a trace stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceDeltaLine {
    /// Stream key from the originating [`DiscoveredTraceStream`].
    pub file_key: String,
    /// Harness identifier.
    pub harness: String,
    /// Session identifier.
    pub session_id: String,
    /// Rewrite generation (`>= 1`).
    pub generation: u64,
    /// Starting byte offset of this line within the stream.
    pub line_offset: u64,
    /// Byte length of this line including its trailing newline.
    pub line_bytes: u64,
    /// Complete JSONL line text without trailing `\r` or `\n`.
    pub line: String,
}

/// Limits controlling how much unread data a single incremental delta pass may ingest.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReadOptions {
    /// Optional soft byte cap per stream per pass.
    ///
    /// When a stream has more unread bytes than this limit, only complete JSONL lines within the
    /// window are emitted and remaining bytes are deferred to subsequent passes. If a single
    /// complete line exceeds this limit, reading extends to that line's terminating `\n` so the
    /// stream never stalls.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_bytes_per_stream: Option<u64>,
    /// Optional soft total byte budget across all streams in a single `read_deltas_with_options`
    /// pass. Streams after the budget is exhausted are deferred to subsequent passes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_bytes: Option<u64>,
}

/// Batch of delta lines and updated watermarks produced by a single incremental read pass.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceDeltaBatch {
    /// Newly-appended complete JSONL lines in stream order.
    pub lines: Vec<TraceDeltaLine>,
    /// Updated watermarks to persist once downstream processing succeeds.
    pub updated_watermarks: Vec<FileWatermarkState>,
}

impl TraceDeltaBatch {
    /// Returns `true` when neither new lines nor watermark updates were produced.
    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.updated_watermarks.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn watermark_fast_path_check() {
        let wm = FileWatermarkState {
            file_key: "/tmp/s.jsonl".to_owned(),
            harness: "codex".to_owned(),
            session_id: "s1".to_owned(),
            generation: 1,
            acked_offset: 256,
            cursor_token: None,
            prefix_4k_sha256: Some("abc".to_owned()),
            last_mtime_ns: 1_000,
            last_size: 256,
        };
        assert!(wm.is_fully_acked_unchanged(256, 1_000));
        assert!(!wm.is_fully_acked_unchanged(300, 1_000));
        assert!(!wm.is_fully_acked_unchanged(256, 2_000));

        let partial = FileWatermarkState {
            acked_offset: 200,
            ..wm
        };
        assert!(!partial.is_fully_acked_unchanged(256, 1_000));
    }

    #[test]
    fn delta_batch_serde_roundtrip() {
        let mut batch = TraceDeltaBatch::default();
        assert!(batch.is_empty());

        batch.lines.push(TraceDeltaLine {
            file_key: "/tmp/s.jsonl".to_owned(),
            harness: "cursor".to_owned(),
            session_id: "sess-1".to_owned(),
            generation: 1,
            line_offset: 0,
            line_bytes: 28,
            line: r#"{"role":"user","text":"hi"}"#.to_owned(),
        });
        batch.updated_watermarks.push(FileWatermarkState {
            file_key: "/tmp/s.jsonl".to_owned(),
            harness: "cursor".to_owned(),
            session_id: "sess-1".to_owned(),
            generation: 1,
            acked_offset: 28,
            last_mtime_ns: 42,
            last_size: 28,
            ..FileWatermarkState::default()
        });
        assert!(!batch.is_empty());

        let json = serde_json::to_string(&batch).unwrap();
        let roundtrip: TraceDeltaBatch = serde_json::from_str(&json).unwrap();
        assert_eq!(roundtrip, batch);
    }
}
