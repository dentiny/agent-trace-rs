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
use crate::fs_utils::{resolve_existing_dir, resolve_existing_path};
use crate::types::{DiscoveredTraceStream, FileWatermarkState, ReadOptions, TraceDeltaBatch};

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

    /// Discover a single trace stream from an explicit file path.
    ///
    /// # Errors
    ///
    /// Returns [`TailError::InvalidInput`] if this tailer does not support single-file discovery
    /// or the file does not match the harness's expected format, or [`TailError::Io`] on I/O
    /// errors.
    fn discover_file(&self, file_path: &Path, _out: &mut Vec<DiscoveredTraceStream>) -> Result<()> {
        Err(TailError::InvalidInput(format!(
            "harness '{}' does not support single-file trace root '{}'",
            self.name(),
            file_path.display()
        )))
    }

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

    /// Read newly-appended complete JSONL records from `stream` honoring `options` (such as
    /// per-stream byte caps).
    ///
    /// # Errors
    ///
    /// Returns [`TailError::Io`] if reading the underlying file(s) fails.
    fn read_delta_with_options(
        &self,
        stream: &DiscoveredTraceStream,
        existing: Option<&FileWatermarkState>,
        options: &ReadOptions,
        batch: &mut TraceDeltaBatch,
    ) -> Result<()> {
        let _ = options;
        self.read_delta(stream, existing, batch)
    }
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
        "claude-code" | "claude_code" => Box::new(ClaudeCodeTailer),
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
///   directory or single `.jsonl` file, or falls back to the harness's `default_root(home_dir)`
///   when `root_dir` is `None`.
/// - When `harness_filter` is `None`: treats `root_dir` (or `home_dir`) as a home-style root
///   directory and scans all compiled-in built-in harnesses whose default subdirectories exist.
///
/// Returned streams are sorted deterministically by `(harness, session_id, file_key)`.
///
/// # Errors
///
/// Returns [`TailError::RootNotFound`] if an explicit `root_dir` does not exist,
/// [`TailError::InvalidInput`] if a custom harness is requested without `root_dir`, if a single
/// file is passed without `harness_filter` or without a `.jsonl` extension, or if `home_dir`
/// cannot be resolved, or [`TailError::Io`] on filesystem errors.
pub fn discover_streams(
    root_dir: Option<&Path>,
    harness_filter: Option<&str>,
    home_dir: Option<&Path>,
) -> Result<Vec<DiscoveredTraceStream>> {
    let mut streams = Vec::new();

    if let Some(harness_name) = harness_filter.filter(|s| !s.trim().is_empty()) {
        let tailer = create_tailer(harness_name);
        if let Some(path) = root_dir {
            let resolved = resolve_existing_path(path)?;
            if resolved.is_file() {
                tailer.discover_file(&resolved, &mut streams)?;
            } else {
                tailer.discover(&resolved, false, &mut streams)?;
            }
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
            Some(path) => {
                if path.is_file() {
                    return Err(TailError::InvalidInput(
                        "harness is required when root_dir points to a single file".to_owned(),
                    ));
                }
                resolve_existing_dir(path)?
            }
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
/// Streams that vanish concurrently (`ErrorKind::NotFound`) are skipped gracefully without
/// failing the batch.
///
/// # Errors
///
/// Returns [`TailError::Io`] if reading any stream fails with an unrecoverable I/O error.
pub fn read_deltas<S: BuildHasher>(
    streams: &[DiscoveredTraceStream],
    existing_watermarks: &HashMap<String, FileWatermarkState, S>,
) -> Result<TraceDeltaBatch> {
    read_deltas_with_options(streams, existing_watermarks, &ReadOptions::default())
}

/// Read newly-appended complete JSONL delta lines across `streams` while enforcing `options`
/// (such as per-stream and total byte budgets to bound cold-start memory usage).
///
/// # Errors
///
/// Returns [`TailError::Io`] if reading any stream fails with an unrecoverable I/O error.
pub fn read_deltas_with_options<S: BuildHasher>(
    streams: &[DiscoveredTraceStream],
    existing_watermarks: &HashMap<String, FileWatermarkState, S>,
    options: &ReadOptions,
) -> Result<TraceDeltaBatch> {
    if options.max_total_bytes == Some(0) || options.max_bytes_per_stream == Some(0) {
        return Ok(TraceDeltaBatch::default());
    }

    let mut tailers: HashMap<&str, Box<dyn TraceTailer>> = HashMap::new();
    let mut batch = TraceDeltaBatch::default();
    let mut total_bytes_used: u64 = 0;

    for stream in streams {
        let effective_stream_cap = match (options.max_bytes_per_stream, options.max_total_bytes) {
            (stream_cap, Some(total_cap)) => {
                let remaining = total_cap.saturating_sub(total_bytes_used);
                if remaining == 0 {
                    break;
                }
                Some(stream_cap.map_or(remaining, |cap| cap.min(remaining)))
            }
            (stream_cap, None) => stream_cap,
        };
        let stream_options = ReadOptions {
            max_bytes_per_stream: effective_stream_cap,
            max_total_bytes: None,
        };

        let tailer = tailers
            .entry(stream.harness.as_str())
            .or_insert_with(|| create_tailer(&stream.harness));
        let existing = existing_watermarks.get(&stream.file_key);
        let prev_lines = batch.lines.len();
        tailer.read_delta_with_options(stream, existing, &stream_options, &mut batch)?;
        let emitted_bytes: u64 = batch.lines[prev_lines..].iter().map(|l| l.line_bytes).sum();
        total_bytes_used = total_bytes_used.saturating_add(emitted_bytes);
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
