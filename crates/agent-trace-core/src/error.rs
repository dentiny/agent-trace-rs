//! Error types for `agent-trace-core`.

use thiserror::Error;

/// Crate-level result alias.
pub type Result<T> = std::result::Result<T, TraceError>;

/// Errors produced when parsing, validating, or serializing ATIF-v1.8 trajectories.
#[derive(Debug, Error)]
pub enum TraceError {
    /// Failed to parse or serialize JSON.
    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),

    /// Failed while reading from a streaming input source.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// A JSONL line was not a valid JSON object record.
    #[error("malformed trace line: {0}")]
    MalformedLine(String),

    /// An unrecognized strict ATIF source value was encountered.
    #[error("invalid ATIF source '{0}': expected 'system', 'user', or 'agent'")]
    InvalidSource(String),

    /// A trajectory document failed ATIF-v1.8 structural validation.
    #[error("invalid ATIF trajectory: {0}")]
    Validation(String),
}
