//! Antigravity trace discovery and multi-chunk JSONL directory tailer (`~/.gemini/antigravity`).

use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

use crate::error::Result;
use crate::framing::emit_complete_jsonl_lines;
use crate::fs_utils::{
    compute_sha256_hex, is_skippable_walk_err, is_vanished_err, metadata_mtime_ns,
    prefix_matches_previous, read_bounded_delta_reusing_prefix, read_file_range,
};
use crate::tailer::jsonl::{
    read_single_file_delta, read_single_file_delta_with_options, walk_jsonl_dir,
    JsonlDiscoveryHooks,
};
use crate::tailer::TraceTailer;
use crate::types::{
    DiscoveredTraceStream, FileWatermarkState, ReadOptions, TraceDeltaBatch, TRACE_JSONL_SUFFIX,
    TRACE_PREFIX_HASH_BYTES,
};

/// Opaque cursor format owned by [`AntigravityTailer`]:
/// `v1:<chunk_len>:<chunk_name>:<carry_len>:<carry_over>:<first_chunk_size>`
#[derive(Debug, Default, Clone, PartialEq, Eq)]
struct AntigravityCursor {
    last_chunk_name: String,
    carry_over: String,
    first_chunk_size: u64,
}

impl AntigravityCursor {
    fn encode(&self) -> String {
        format!(
            "v1:{}:{}:{}:{}:{}",
            self.last_chunk_name.len(),
            self.last_chunk_name,
            self.carry_over.len(),
            self.carry_over,
            self.first_chunk_size
        )
    }

    fn parse(token: &str) -> Option<Self> {
        let rest = token.strip_prefix("v1:")?;
        let (last_chunk_name, rest) = parse_len_prefixed_field(rest)?;
        let rest = rest.strip_prefix(':')?;
        let (carry_over, rest) = parse_len_prefixed_field(rest)?;
        let rest = rest.strip_prefix(':')?;
        if rest.is_empty() {
            return None;
        }
        let first_chunk_size = rest.parse::<u64>().ok()?;
        Some(Self {
            last_chunk_name: last_chunk_name.to_owned(),
            carry_over: carry_over.to_owned(),
            first_chunk_size,
        })
    }
}

fn parse_len_prefixed_field(input: &str) -> Option<(&str, &str)> {
    let colon = input.find(':')?;
    if colon == 0 {
        return None;
    }
    let field_len: usize = input[..colon].parse().ok()?;
    let body = &input[colon + 1..];
    if field_len > body.len() || !body.is_char_boundary(field_len) {
        return None;
    }
    Some((&body[..field_len], &body[field_len..]))
}

fn extract_chunk_session_id(canonical_dir: &Path) -> String {
    let parts: Vec<String> = canonical_dir
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect();
    if parts.len() >= 3 {
        parts[parts.len() - 3].clone()
    } else {
        "antigravity".to_owned()
    }
}

fn list_sorted_chunk_names(dir: &Path) -> Result<Vec<String>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if is_vanished_err(&err) => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut chunks = Vec::new();
    for entry_res in entries {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(err) if is_skippable_walk_err(&err) => continue,
            Err(err) => return Err(err.into()),
        };
        let is_file = match entry.file_type() {
            Ok(ft) => ft.is_file(),
            Err(err) if is_skippable_walk_err(&err) => continue,
            Err(err) => return Err(err.into()),
        };
        if !is_file {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.ends_with(TRACE_JSONL_SUFFIX) {
            chunks.push(name);
        }
    }
    chunks.sort();
    Ok(chunks)
}

/// Tailer for Antigravity JSONL transcripts under `~/.gemini/antigravity`, supporting both
/// multi-chunk `chunks/transcript_full/*.jsonl` directory streams and standalone `.jsonl` files.
#[derive(Debug, Default, Clone, Copy)]
pub struct AntigravityTailer;

impl JsonlDiscoveryHooks for AntigravityTailer {
    fn harness_name(&self) -> &'static str {
        "antigravity"
    }

    fn try_handle_directory(
        &self,
        dir: &Path,
        rel_parts: &[String],
        out: &mut Vec<DiscoveredTraceStream>,
    ) -> Result<bool> {
        let is_transcript_dir = rel_parts.len() >= 2
            && rel_parts[rel_parts.len() - 1] == "transcript_full"
            && rel_parts[rel_parts.len() - 2] == "chunks";
        if !is_transcript_dir {
            return Ok(false);
        }

        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(err) if is_skippable_walk_err(&err) => return Ok(true),
            Err(err) => return Err(err.into()),
        };
        let mut total_size = 0u64;
        let mut max_mtime_ns = 0i64;
        let mut found_any = false;
        for entry_res in entries {
            let entry = match entry_res {
                Ok(entry) => entry,
                Err(err) if is_skippable_walk_err(&err) => continue,
                Err(err) => return Err(err.into()),
            };
            let is_file = match entry.file_type() {
                Ok(ft) => ft.is_file(),
                Err(err) if is_skippable_walk_err(&err) => continue,
                Err(err) => return Err(err.into()),
            };
            if !is_file {
                continue;
            }
            let name = entry.file_name().to_string_lossy().into_owned();
            if !name.ends_with(TRACE_JSONL_SUFFIX) {
                continue;
            }
            if let Ok(meta) = entry.metadata() {
                found_any = true;
                total_size = total_size.saturating_add(meta.len());
                max_mtime_ns = max_mtime_ns.max(metadata_mtime_ns(&meta));
            }
        }
        if !found_any {
            return Ok(true);
        }

        let canonical_dir = match fs::canonicalize(dir) {
            Ok(path) => path,
            Err(err) if is_skippable_walk_err(&err) => return Ok(true),
            Err(err) => return Err(err.into()),
        };
        let file_key = canonical_dir.to_string_lossy().into_owned();
        let session_id = extract_chunk_session_id(&canonical_dir);
        out.push(DiscoveredTraceStream {
            file_key,
            harness: self.harness_name().to_owned(),
            session_id,
            path: canonical_dir,
            size_bytes: total_size,
            mtime_ns: max_mtime_ns,
        });
        Ok(true)
    }
}

impl TraceTailer for AntigravityTailer {
    fn name(&self) -> &'static str {
        "antigravity"
    }

    fn default_root(&self, home_dir: &Path) -> Option<PathBuf> {
        Some(home_dir.join(".gemini").join("antigravity"))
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
        if !stream.path.is_dir() {
            return read_single_file_delta(stream, existing, batch);
        }
        read_chunk_directory_delta(stream, existing, &ReadOptions::default(), batch)
    }

    fn read_delta_with_options(
        &self,
        stream: &DiscoveredTraceStream,
        existing: Option<&FileWatermarkState>,
        options: &ReadOptions,
        batch: &mut TraceDeltaBatch,
    ) -> Result<()> {
        if !stream.path.is_dir() {
            return read_single_file_delta_with_options(stream, existing, options, batch);
        }
        read_chunk_directory_delta(stream, existing, options, batch)
    }
}

struct ChunkDirectorySnapshot {
    first_file: File,
    first_size: u64,
    first_prefix_buf: Option<Vec<u8>>,
    current_prefix_hash: String,
    chunk_sizes: Vec<u64>,
    total_size: u64,
    max_mtime_ns: i64,
}

impl ChunkDirectorySnapshot {
    fn read_chunk_window(
        &mut self,
        dir: &Path,
        idx: usize,
        name: &str,
        chunk_start: u64,
        remaining_cap: Option<u64>,
    ) -> Result<Option<(Vec<u8>, bool)>> {
        let chunk_size = self.chunk_sizes[idx];
        if idx == 0 {
            let prefix = self.first_prefix_buf.take().unwrap_or_default();
            return read_bounded_delta_reusing_prefix(
                &mut self.first_file,
                chunk_start,
                chunk_size,
                prefix,
                remaining_cap,
            )
            .map(Some);
        }
        let mut opened_chunk = match File::open(dir.join(name)) {
            Ok(file) => file,
            Err(err) if is_vanished_err(&err) => return Ok(None),
            Err(err) => return Err(err.into()),
        };
        read_bounded_delta_reusing_prefix(
            &mut opened_chunk,
            chunk_start,
            chunk_size,
            Vec::new(),
            remaining_cap,
        )
        .map(Some)
    }
}

fn is_chunk_dir_unchanged(
    stream: &DiscoveredTraceStream,
    existing: Option<&FileWatermarkState>,
    prev_cursor: Option<&AntigravityCursor>,
    last_chunk_name: &str,
) -> bool {
    let (Some(wm), Some(cursor)) = (existing, prev_cursor) else {
        return false;
    };
    if stream.size_bytes != wm.last_size
        || stream.mtime_ns != wm.last_mtime_ns
        || cursor.last_chunk_name != last_chunk_name
        || !cursor.carry_over.is_empty()
    {
        return false;
    }
    fs::metadata(stream.path.join(last_chunk_name))
        .is_ok_and(|last_meta| wm.acked_offset == last_meta.len())
}

fn inspect_chunk_directory(
    dir: &Path,
    chunks: &[String],
) -> Result<Option<ChunkDirectorySnapshot>> {
    let mut first_file = match File::open(dir.join(&chunks[0])) {
        Ok(file) => file,
        Err(err) if is_vanished_err(&err) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let first_meta = match first_file.metadata() {
        Ok(meta) => meta,
        Err(err) if is_vanished_err(&err) => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    let first_size = first_meta.len();
    let first_prefix_end =
        first_size.min(u64::try_from(TRACE_PREFIX_HASH_BYTES).unwrap_or(u64::MAX));
    let first_prefix_buf = read_file_range(&mut first_file, 0, first_prefix_end)?;
    let current_prefix_hash = compute_sha256_hex(&first_prefix_buf);

    let mut total_size = first_size;
    let mut max_mtime_ns = metadata_mtime_ns(&first_meta);
    let mut chunk_sizes = vec![0u64; chunks.len()];
    chunk_sizes[0] = first_size;
    for (idx, name) in chunks.iter().enumerate().skip(1) {
        if let Ok(meta) = fs::metadata(dir.join(name)) {
            chunk_sizes[idx] = meta.len();
            total_size = total_size.saturating_add(meta.len());
            max_mtime_ns = max_mtime_ns.max(metadata_mtime_ns(&meta));
        }
    }

    Ok(Some(ChunkDirectorySnapshot {
        first_file,
        first_size,
        first_prefix_buf: Some(first_prefix_buf),
        current_prefix_hash,
        chunk_sizes,
        total_size,
        max_mtime_ns,
    }))
}

fn read_chunk_directory_delta(
    stream: &DiscoveredTraceStream,
    existing: Option<&FileWatermarkState>,
    options: &ReadOptions,
    batch: &mut TraceDeltaBatch,
) -> Result<()> {
    if options.max_bytes_per_stream == Some(0) {
        return Ok(());
    }
    let chunks = list_sorted_chunk_names(&stream.path)?;
    let Some(last_chunk_name) = chunks.last() else {
        return Ok(());
    };

    let prev_cursor = existing
        .and_then(|wm| wm.cursor_token.as_deref())
        .and_then(AntigravityCursor::parse);
    if is_chunk_dir_unchanged(stream, existing, prev_cursor.as_ref(), last_chunk_name) {
        return Ok(());
    }

    let Some(mut snap) = inspect_chunk_directory(&stream.path, &chunks)? else {
        return Ok(());
    };

    let (generation, start_chunk_idx, start_offset, mut carry_over) = resolve_resume_position(
        existing,
        prev_cursor.as_ref(),
        &chunks,
        &snap.chunk_sizes,
        snap.total_size,
        snap.first_prefix_buf.as_deref().unwrap_or_default(),
        &snap.current_prefix_hash,
    );

    let mut chunk_stream_offset: u64 = snap.chunk_sizes[..start_chunk_idx].iter().copied().sum();
    let mut final_acked_offset = start_offset;
    let mut final_chunk_name = chunks[start_chunk_idx].clone();
    let mut bytes_emitted: u64 = 0;

    for (idx, name) in chunks.iter().enumerate().skip(start_chunk_idx) {
        let remaining_cap = options
            .max_bytes_per_stream
            .map(|cap| cap.saturating_sub(bytes_emitted));
        if remaining_cap == Some(0) {
            break;
        }

        let is_last_chunk = idx + 1 == chunks.len();
        let chunk_start = if idx == start_chunk_idx {
            start_offset
        } else {
            0
        };
        let chunk_size = snap.chunk_sizes[idx];

        let Some((delta_buf, hit_cap)) =
            snap.read_chunk_window(&stream.path, idx, name, chunk_start, remaining_cap)?
        else {
            return Ok(());
        };

        let consumed = emit_complete_jsonl_lines(
            stream,
            generation,
            chunk_stream_offset.saturating_add(chunk_start),
            &delta_buf,
            &mut carry_over,
            &mut batch.lines,
        );
        bytes_emitted = bytes_emitted.saturating_add(u64::try_from(consumed).unwrap_or(u64::MAX));
        chunk_stream_offset = chunk_stream_offset.saturating_add(chunk_size);
        final_chunk_name.clone_from(name);

        if hit_cap || is_last_chunk {
            final_acked_offset = chunk_start + u64::try_from(consumed).unwrap_or(u64::MAX);
            if hit_cap {
                break;
            }
        } else {
            if consumed < delta_buf.len() {
                carry_over.extend_from_slice(&delta_buf[consumed..]);
            }
            final_acked_offset = chunk_size;
        }
    }

    let next_cursor = AntigravityCursor {
        last_chunk_name: final_chunk_name,
        carry_over: String::from_utf8_lossy(&carry_over).into_owned(),
        first_chunk_size: snap.first_size,
    };

    batch.updated_watermarks.push(FileWatermarkState {
        file_key: stream.file_key.clone(),
        harness: stream.harness.clone(),
        session_id: stream.session_id.clone(),
        generation,
        acked_offset: final_acked_offset,
        cursor_token: Some(next_cursor.encode()),
        prefix_4k_sha256: Some(snap.current_prefix_hash),
        last_mtime_ns: snap.max_mtime_ns,
        last_size: snap.total_size,
    });
    Ok(())
}

fn resolve_resume_position(
    existing: Option<&FileWatermarkState>,
    prev_cursor: Option<&AntigravityCursor>,
    chunks: &[String],
    chunk_sizes: &[u64],
    total_size: u64,
    first_prefix_buf: &[u8],
    current_prefix_hash: &str,
) -> (u64, usize, u64, Vec<u8>) {
    let Some(wm) = existing else {
        return (1, 0, 0, Vec::new());
    };

    let Some(cursor) = prev_cursor else {
        return (wm.generation + 1, 0, 0, Vec::new());
    };

    let rewritten = total_size < wm.last_size
        || !prefix_matches_previous(
            first_prefix_buf,
            current_prefix_hash,
            cursor.first_chunk_size,
            wm.prefix_4k_sha256.as_deref(),
        );

    if !rewritten {
        if let Some(found_idx) = chunks.iter().position(|c| c == &cursor.last_chunk_name) {
            if chunk_sizes[found_idx] >= wm.acked_offset {
                return (
                    wm.generation,
                    found_idx,
                    wm.acked_offset,
                    cursor.carry_over.as_bytes().to_vec(),
                );
            }
        }
    }

    (wm.generation + 1, 0, 0, Vec::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursor_encode_and_parse_roundtrips_special_characters() {
        let cursor = AntigravityCursor {
            last_chunk_name: "chunk:0002.jsonl".to_owned(),
            carry_over: "{\"text\":\"a:b\\nc".to_owned(),
            first_chunk_size: 4096,
        };
        let encoded = cursor.encode();
        assert_eq!(AntigravityCursor::parse(&encoded), Some(cursor));

        assert_eq!(AntigravityCursor::parse(""), None);
        assert_eq!(AntigravityCursor::parse("v2:1:a:0::10"), None);
        assert_eq!(AntigravityCursor::parse("v1:99:short:0::10"), None);
        assert_eq!(AntigravityCursor::parse("v1:1:a:0::notnum"), None);
    }

    #[test]
    fn extract_chunk_session_id_picks_grandparent_directory() {
        assert_eq!(
            extract_chunk_session_id(Path::new("/tmp/root/sess-42/chunks/transcript_full")),
            "sess-42"
        );
        assert_eq!(
            extract_chunk_session_id(Path::new("/chunks/transcript_full")),
            "antigravity"
        );
    }
}
