//! Multi-harness coding-agent trace discovery and incremental watermark delta types.

pub mod error;
pub mod types;

pub use error::{Result, TailError};
pub use types::{
    DiscoveredTraceStream, FileWatermarkState, TraceDeltaBatch, TraceDeltaLine, TRACE_JSONL_SUFFIX,
    TRACE_PREFIX_HASH_BYTES,
};
