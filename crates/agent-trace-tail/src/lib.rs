//! Multi-harness coding-agent trace discovery and incremental watermark delta reader.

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
    builtin_tailers, create_tailer, discover_streams, read_deltas, GenericJsonlTailer, TraceTailer,
};
pub use types::{
    DiscoveredTraceStream, FileWatermarkState, TraceDeltaBatch, TraceDeltaLine, TRACE_JSONL_SUFFIX,
    TRACE_PREFIX_HASH_BYTES,
};
