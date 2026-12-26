//! Error types for `agent-trace-tail`.

use std::path::PathBuf;

use thiserror::Error;

/// Crate-level result alias.
pub type Result<T> = std::result::Result<T, TailError>;

/// Errors produced during trace stream discovery or incremental delta reading.
#[derive(Debug, Error)]
pub enum TailError {
    /// Filesystem I/O failure.
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// Configured root directory does not exist or is not a directory.
    #[error("trace root directory does not exist: {}", .0.display())]
    RootNotFound(PathBuf),

    /// Invalid caller input (e.g. missing `root_dir` for a custom harness).
    #[error("invalid input: {0}")]
    InvalidInput(String),
}
