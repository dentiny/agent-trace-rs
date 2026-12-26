//! Generic JSONL trace discovery and rewrite-aware incremental delta reader.

use std::fs::{self, File};
use std::path::Path;

use crate::error::Result;
use crate::framing::emit_complete_jsonl_lines;
use crate::fs_utils::{
    compute_sha256_hex, default_session_id, is_skippable_walk_err, is_vanished_err,
    metadata_mtime_ns, prefix_matches_previous, read_bounded_delta_reusing_prefix, read_file_range,
    try_build_single_file_stream,
};
use crate::tailer::TraceTailer;
use crate::types::{
    DiscoveredTraceStream, FileWatermarkState, ReadOptions, TraceDeltaBatch, TRACE_JSONL_SUFFIX,
    TRACE_PREFIX_HASH_BYTES,
};

/// Hooks customizing directory traversal for JSONL-based harnesses.
pub(crate) trait JsonlDiscoveryHooks {
    /// Harness name attached to discovered streams.
    fn harness_name(&self) -> &str;

    /// Return `true` when `dir` is handled as a stream itself (skipping recursion into it).
    fn try_handle_directory(
        &self,
        _dir: &Path,
        _rel_parts: &[String],
        _out: &mut Vec<DiscoveredTraceStream>,
    ) -> Result<bool> {
        Ok(false)
    }

    /// Return `true` when a `.jsonl` file at `rel_parts` should be included.
    fn should_include_file(&self, _rel_parts: &[String], _default_layout: bool) -> bool {
        true
    }

    /// Extract a session identifier from a discovered `.jsonl` file path.
    fn extract_session_id(&self, file_path: &Path, rel_parts: &[String]) -> String {
        default_session_id(file_path, rel_parts)
    }
}

/// Recursively walk `root_dir`, emitting discovered `.jsonl` streams via `hooks`.
pub(crate) fn walk_jsonl_dir<H: JsonlDiscoveryHooks>(
    hooks: &H,
    root_dir: &Path,
    default_layout: bool,
    out: &mut Vec<DiscoveredTraceStream>,
) -> Result<()> {
    let mut rel_parts = Vec::new();
    walk_recursive(hooks, root_dir, default_layout, &mut rel_parts, out)
}

fn walk_recursive<H: JsonlDiscoveryHooks>(
    hooks: &H,
    dir: &Path,
    default_layout: bool,
    rel_parts: &mut Vec<String>,
    out: &mut Vec<DiscoveredTraceStream>,
) -> Result<()> {
    if hooks.try_handle_directory(dir, rel_parts, out)? {
        return Ok(());
    }

    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if is_skippable_walk_err(&err) => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    for entry_res in entries {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(err) if is_skippable_walk_err(&err) => continue,
            Err(err) => return Err(err.into()),
        };
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) if is_skippable_walk_err(&err) => continue,
            Err(err) => return Err(err.into()),
        };

        rel_parts.push(name);
        if file_type.is_dir() {
            walk_recursive(hooks, &path, default_layout, rel_parts, out)?;
        } else if file_type.is_file() {
            let matches_ext = rel_parts
                .last()
                .is_some_and(|n| n.ends_with(TRACE_JSONL_SUFFIX));
            if matches_ext && hooks.should_include_file(rel_parts, default_layout) {
                let session_id = hooks.extract_session_id(&path, rel_parts);
                if let Some(stream) =
                    try_build_single_file_stream(hooks.harness_name(), session_id, &path)
                {
                    out.push(stream);
                }
            }
        }
        rel_parts.pop();
    }
    Ok(())
}

/// Read newly-appended complete JSONL lines from a single-file stream, detecting truncation
/// or 4KB-prefix rewrites and bumping `generation` accordingly.
pub(crate) fn read_single_file_delta(
    stream: &DiscoveredTraceStream,
    existing: Option<&FileWatermarkState>,
    batch: &mut TraceDeltaBatch,
) -> Result<()> {
    read_single_file_delta_with_options(stream, existing, &ReadOptions::default(), batch)
}

/// Read newly-appended complete JSONL lines from a single-file stream with optional byte limits,
/// skipping files that vanished concurrently (`ErrorKind::NotFound`).
pub(crate) fn read_single_file_delta_with_options(
    stream: &DiscoveredTraceStream,
    existing: Option<&FileWatermarkState>,
    options: &ReadOptions,
    batch: &mut TraceDeltaBatch,
) -> Result<()> {
    if options.max_bytes_per_stream == Some(0) {
        return Ok(());
    }
    if existing.is_some_and(|wm| wm.is_fully_acked_unchanged(stream.size_bytes, stream.mtime_ns)) {
        return Ok(());
    }

    let mut file = match File::open(&stream.path) {
        Ok(file) => file,
        Err(err) if is_vanished_err(&err) => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let meta = match file.metadata() {
        Ok(meta) => meta,
        Err(err) if is_vanished_err(&err) => return Ok(()),
        Err(err) => return Err(err.into()),
    };
    let file_size = meta.len();
    let mtime_ns = metadata_mtime_ns(&meta);

    if existing.is_some_and(|wm| wm.is_fully_acked_unchanged(file_size, mtime_ns)) {
        return Ok(());
    }

    let prefix_end = file_size.min(u64::try_from(TRACE_PREFIX_HASH_BYTES).unwrap_or(u64::MAX));
    let prefix_buf = read_file_range(&mut file, 0, prefix_end)?;
    let current_prefix_hash = compute_sha256_hex(&prefix_buf);

    let (generation, start_offset) = match existing {
        None => (1, 0),
        Some(wm) => {
            let rewritten = file_size < wm.acked_offset
                || file_size < wm.last_size
                || !prefix_matches_previous(
                    &prefix_buf,
                    &current_prefix_hash,
                    wm.last_size,
                    wm.prefix_4k_sha256.as_deref(),
                );
            if rewritten {
                (wm.generation + 1, 0)
            } else {
                (wm.generation, wm.acked_offset)
            }
        }
    };

    let (delta_buf, _hit_cap) = read_bounded_delta_reusing_prefix(
        &mut file,
        start_offset,
        file_size,
        prefix_buf,
        options.max_bytes_per_stream,
    )?;
    let mut unused_carry = Vec::new();
    let consumed = emit_complete_jsonl_lines(
        stream,
        generation,
        start_offset,
        &delta_buf,
        &mut unused_carry,
        &mut batch.lines,
    );

    batch.updated_watermarks.push(FileWatermarkState {
        file_key: stream.file_key.clone(),
        harness: stream.harness.clone(),
        session_id: stream.session_id.clone(),
        generation,
        acked_offset: start_offset + u64::try_from(consumed).unwrap_or(u64::MAX),
        cursor_token: None,
        prefix_4k_sha256: Some(current_prefix_hash),
        last_mtime_ns: mtime_ns,
        last_size: file_size,
    });
    Ok(())
}

/// Generic single-file JSONL tailer for custom harnesses (e.g. `"grok-bot"`).
#[derive(Debug, Clone)]
pub struct GenericJsonlTailer {
    harness_name: String,
}

impl GenericJsonlTailer {
    /// Create a generic JSONL tailer tagged with `harness_name`.
    pub fn new(harness_name: impl Into<String>) -> Self {
        Self {
            harness_name: harness_name.into(),
        }
    }
}

impl JsonlDiscoveryHooks for GenericJsonlTailer {
    fn harness_name(&self) -> &str {
        &self.harness_name
    }
}

impl TraceTailer for GenericJsonlTailer {
    fn name(&self) -> &str {
        &self.harness_name
    }

    fn discover(
        &self,
        root_dir: &Path,
        default_layout: bool,
        out: &mut Vec<DiscoveredTraceStream>,
    ) -> Result<()> {
        walk_jsonl_dir(self, root_dir, default_layout, out)
    }

    fn read_delta(
        &self,
        stream: &DiscoveredTraceStream,
        existing: Option<&FileWatermarkState>,
        batch: &mut TraceDeltaBatch,
    ) -> Result<()> {
        read_single_file_delta(stream, existing, batch)
    }

    fn read_delta_with_options(
        &self,
        stream: &DiscoveredTraceStream,
        existing: Option<&FileWatermarkState>,
        options: &ReadOptions,
        batch: &mut TraceDeltaBatch,
    ) -> Result<()> {
        read_single_file_delta_with_options(stream, existing, options, batch)
    }
}
