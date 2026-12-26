//! Multi-harness coding-agent trace discovery and incremental watermark delta reader.
//!
//! # Quick Start
//!
//! ```rust
//! use std::collections::HashMap;
//! use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};
//!
//! let dir = tempfile::tempdir().unwrap();
//! std::fs::write(
//!     dir.path().join("sess-1.jsonl"),
//!     "{\"role\":\"user\",\"content\":\"hello\"}\n",
//! )
//! .unwrap();
//!
//! let streams = discover_streams(Some(dir.path()), Some("my-harness"), None).unwrap();
//! let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
//! let batch = read_deltas(&streams, &watermarks).unwrap();
//! assert_eq!(batch.lines.len(), 1);
//! assert_eq!(batch.lines[0].session_id, "sess-1");
//!
//! for wm in batch.updated_watermarks {
//!     watermarks.insert(wm.file_key.clone(), wm);
//! }
//! // Subsequent reads with unchanged files return an empty delta batch.
//! let empty = read_deltas(&streams, &watermarks).unwrap();
//! assert!(empty.lines.is_empty());
//! ```

pub mod error;
pub(crate) mod framing;
pub(crate) mod fs_utils;
pub mod tailer;
pub mod types;

pub use error::{Result, TailError};
#[cfg(feature = "antigravity")]
pub use tailer::AntigravityTailer;
#[cfg(feature = "claude-code")]
pub use tailer::ClaudeCodeTailer;
#[cfg(feature = "codex")]
pub use tailer::CodexTailer;
#[cfg(feature = "cursor")]
pub use tailer::CursorTailer;
pub use tailer::{
    builtin_tailers, create_tailer, discover_streams, read_deltas, read_deltas_with_options,
    GenericJsonlTailer, TraceTailer,
};
pub use types::{
    DiscoveredTraceStream, FileWatermarkState, ReadOptions, TraceDeltaBatch, TraceDeltaLine,
    TRACE_JSONL_SUFFIX, TRACE_PREFIX_HASH_BYTES,
};
