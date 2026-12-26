//! Pluggable multi-harness trace stream discovery and incremental delta readers.

#[cfg(feature = "antigravity")]
pub mod antigravity;
#[cfg(feature = "claude-code")]
pub mod claude_code;
#[cfg(feature = "codex")]
pub mod codex;
#[cfg(feature = "cursor")]
pub mod cursor;
pub mod jsonl;

use std::collections::HashMap;
use std::hash::BuildHasher;
use std::path::{Path, PathBuf};

#[cfg(feature = "antigravity")]
pub use antigravity::AntigravityTailer;
#[cfg(feature = "claude-code")]
pub use claude_code::ClaudeCodeTailer;
#[cfg(feature = "codex")]
pub use codex::CodexTailer;
#[cfg(feature = "cursor")]
pub use cursor::CursorTailer;
pub use jsonl::GenericJsonlTailer;

use crate::error::{Result, TailError};
use crate::fs_utils::resolve_existing_dir;
use crate::types::{DiscoveredTraceStream, FileWatermarkState, TraceDeltaBatch};

/// Discovers and incrementally tails JSONL trace streams for a specific coding-agent harness.
pub trait TraceTailer: Send + Sync {
    /// Stable harness identifier (e.g. `"codex"`, `"claude-code"`, `"cursor"`, `"antigravity"`).
    fn name(&self) -> &str;

    /// Default trace root under a user home directory, or `None` for custom harnesses.
    fn default_root(&self, _home_dir: &Path) -> Option<PathBuf> {
        None
    }

    /// Discover trace streams under an existing `root_dir`.
    ///
    /// `default_layout` is `true` when scanning the harness's built-in home subdirectory.
    ///
    /// # Errors
    ///
    /// Returns [`TailError::Io`] if directory traversal fails.
    fn discover(
        &self,
        root_dir: &Path,
        default_layout: bool,
        out: &mut Vec<DiscoveredTraceStream>,
    ) -> Result<()>;

    /// Read newly-appended complete JSONL records from `stream`, resuming from `existing`.
    ///
    /// # Errors
    ///
    /// Returns [`TailError::Io`] if reading the underlying file(s) fails.
    fn read_delta(
        &self,
        stream: &DiscoveredTraceStream,
        existing: Option<&FileWatermarkState>,
        batch: &mut TraceDeltaBatch,
    ) -> Result<()>;
}

/// Return all compiled-in built-in harness tailers.
pub fn builtin_tailers() -> Vec<Box<dyn TraceTailer>> {
    vec![
        #[cfg(feature = "antigravity")]
        Box::new(AntigravityTailer),
        #[cfg(feature = "claude-code")]
        Box::new(ClaudeCodeTailer),
        #[cfg(feature = "codex")]
        Box::new(CodexTailer),
        #[cfg(feature = "cursor")]
        Box::new(CursorTailer),
    ]
}

/// Create a tailer for `harness`, falling back to [`GenericJsonlTailer`] for custom or
/// feature-disabled harnesses.
pub fn create_tailer(harness: &str) -> Box<dyn TraceTailer> {
    match harness {
        #[cfg(feature = "antigravity")]
        "antigravity" => Box::new(AntigravityTailer),
        #[cfg(feature = "claude-code")]
        "claude-code" => Box::new(ClaudeCodeTailer),
        #[cfg(feature = "codex")]
        "codex" => Box::new(CodexTailer),
        #[cfg(feature = "cursor")]
        "cursor" => Box::new(CursorTailer),
        _ => Box::new(GenericJsonlTailer::new(harness)),
    }
}

/// Discover coding-agent trace streams on disk.
///
/// - When `harness_filter` is `Some(name)`: scans `root_dir` directly as that harness's trace
///   directory, or falls back to the harness's `default_root(home_dir)` when `root_dir` is `None`.
/// - When `harness_filter` is `None`: treats `root_dir` (or `home_dir`) as a home-style root and
///   scans all compiled-in built-in harnesses whose default subdirectories exist.
///
/// Returned streams are sorted deterministically by `(harness, session_id, file_key)`.
///
/// # Errors
///
/// Returns [`TailError::RootNotFound`] if an explicit `root_dir` does not exist,
/// [`TailError::InvalidInput`] if a custom harness is requested without `root_dir` or if
/// `home_dir` cannot be resolved, or [`TailError::Io`] on filesystem errors.
pub fn discover_streams(
    root_dir: Option<&Path>,
    harness_filter: Option<&str>,
    home_dir: Option<&Path>,
) -> Result<Vec<DiscoveredTraceStream>> {
    let mut streams = Vec::new();

    if let Some(harness_name) = harness_filter.filter(|s| !s.trim().is_empty()) {
        let tailer = create_tailer(harness_name);
        if let Some(dir) = root_dir {
            let resolved = resolve_existing_dir(dir)?;
            tailer.discover(&resolved, false, &mut streams)?;
        } else {
            let home = resolve_home_dir(home_dir)?;
            let target_dir = tailer.default_root(&home).ok_or_else(|| {
                TailError::InvalidInput(format!(
                    "root_dir is required for custom harness '{harness_name}'"
                ))
            })?;
            if target_dir.is_dir() {
                tailer.discover(&target_dir, true, &mut streams)?;
            }
        }
    } else {
        let home_root = match root_dir {
            Some(dir) => resolve_existing_dir(dir)?,
            None => resolve_home_dir(home_dir)?,
        };
        for tailer in builtin_tailers() {
            if let Some(subdir) = tailer.default_root(&home_root) {
                if subdir.is_dir() {
                    tailer.discover(&subdir, true, &mut streams)?;
                }
            }
        }
    }

    streams.sort_by(|a, b| {
        (&a.harness, &a.session_id, &a.file_key).cmp(&(&b.harness, &b.session_id, &b.file_key))
    });
    Ok(streams)
}

/// Read newly-appended complete JSONL delta lines across `streams`, resuming from
/// `existing_watermarks` keyed by `file_key`.
///
/// # Errors
///
/// Returns [`TailError::Io`] if reading any stream fails.
pub fn read_deltas<S: BuildHasher>(
    streams: &[DiscoveredTraceStream],
    existing_watermarks: &HashMap<String, FileWatermarkState, S>,
) -> Result<TraceDeltaBatch> {
    let mut tailers: HashMap<&str, Box<dyn TraceTailer>> = HashMap::new();
    let mut batch = TraceDeltaBatch::default();

    for stream in streams {
        let tailer = tailers
            .entry(stream.harness.as_str())
            .or_insert_with(|| create_tailer(&stream.harness));
        let existing = existing_watermarks.get(&stream.file_key);
        tailer.read_delta(stream, existing, &mut batch)?;
    }
    Ok(batch)
}

fn resolve_home_dir(explicit: Option<&Path>) -> Result<PathBuf> {
    if let Some(dir) = explicit {
        return Ok(dir.to_path_buf());
    }
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .ok_or_else(|| {
            TailError::InvalidInput("could not determine user home directory".to_owned())
        })
}
