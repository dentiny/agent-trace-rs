//! Antigravity trace discovery and multi-chunk JSONL directory tailer (`~/.gemini/antigravity`).

use std::fs::{self, File};
use std::path::{Component, Path, PathBuf};

use crate::error::Result;
use crate::framing::emit_complete_jsonl_lines;
use crate::fs_utils::{compute_sha256_hex, metadata_mtime_ns, read_file_range};
use crate::tailer::jsonl::{read_single_file_delta, walk_jsonl_dir, JsonlDiscoveryHooks};
use crate::tailer::TraceTailer;
use crate::types::{
    DiscoveredTraceStream, FileWatermarkState, TraceDeltaBatch, TRACE_JSONL_SUFFIX,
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
    let mut chunks = Vec::new();
    for entry_res in fs::read_dir(dir)? {
        let entry = entry_res?;
        if !entry.file_type()?.is_file() {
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

        let mut total_size = 0u64;
        let mut max_mtime_ns = 0i64;
        let mut found_any = false;
        for entry_res in fs::read_dir(dir)? {
            let entry = entry_res?;
            if !entry.file_type()?.is_file() {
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

        let canonical_dir = fs::canonicalize(dir)?;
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
        read_chunk_directory_delta(stream, existing, batch)
    }
}

fn read_chunk_directory_delta(
    stream: &DiscoveredTraceStream,
    existing: Option<&FileWatermarkState>,
    batch: &mut TraceDeltaBatch,
) -> Result<()> {
    let chunks = list_sorted_chunk_names(&stream.path)?;
    let (Some(first_chunk_name), Some(last_chunk_name)) = (chunks.first(), chunks.last()) else {
        return Ok(());
    };

    let prev_cursor = existing
        .and_then(|wm| wm.cursor_token.as_deref())
        .and_then(AntigravityCursor::parse);

    // Fast-path skip when aggregate metadata is unchanged and the latest chunk is fully acked.
    if let (Some(wm), Some(cursor)) = (existing, prev_cursor.as_ref()) {
        if stream.size_bytes == wm.last_size
            && stream.mtime_ns == wm.last_mtime_ns
            && cursor.last_chunk_name == *last_chunk_name
            && cursor.carry_over.is_empty()
        {
            if let Ok(last_meta) = fs::metadata(stream.path.join(last_chunk_name)) {
                if wm.acked_offset == last_meta.len() {
                    return Ok(());
                }
            }
        }
    }

    let mut first_file = File::open(stream.path.join(first_chunk_name))?;
    let first_meta = first_file.metadata()?;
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
        if let Ok(meta) = fs::metadata(stream.path.join(name)) {
            chunk_sizes[idx] = meta.len();
            total_size = total_size.saturating_add(meta.len());
            max_mtime_ns = max_mtime_ns.max(metadata_mtime_ns(&meta));
        }
    }

    let (generation, start_chunk_idx, start_offset, mut carry_over) = resolve_resume_position(
        existing,
        prev_cursor.as_ref(),
        &chunks,
        &chunk_sizes,
        total_size,
        &first_prefix_buf,
    );

    let mut chunk_stream_offset: u64 = chunk_sizes[..start_chunk_idx].iter().copied().sum();
    let mut final_acked_offset = start_offset;

    for (idx, name) in chunks.iter().enumerate().skip(start_chunk_idx) {
        let is_last_chunk = idx + 1 == chunks.len();
        let chunk_start = if idx == start_chunk_idx {
            start_offset
        } else {
            0
        };
        let chunk_size = chunk_sizes[idx];

        let mut opened_chunk;
        let active_file = if idx == 0 {
            &mut first_file
        } else {
            opened_chunk = File::open(stream.path.join(name))?;
            &mut opened_chunk
        };

        let delta_buf = read_file_range(active_file, chunk_start, chunk_size)?;
        let consumed = emit_complete_jsonl_lines(
            stream,
            generation,
            chunk_stream_offset.saturating_add(chunk_start),
            &delta_buf,
            &mut carry_over,
            &mut batch.lines,
        );
        chunk_stream_offset = chunk_stream_offset.saturating_add(chunk_size);

        if is_last_chunk {
            // Active chunk: leave any partial trailing line unacked until its newline arrives.
            final_acked_offset = chunk_start + u64::try_from(consumed).unwrap_or(u64::MAX);
        } else {
            // Sealed chunk: carry any incomplete trailing fragment into the next chunk.
            if consumed < delta_buf.len() {
                carry_over.extend_from_slice(&delta_buf[consumed..]);
            }
            final_acked_offset = chunk_size;
        }
    }

    let next_cursor = AntigravityCursor {
        last_chunk_name: last_chunk_name.clone(),
        carry_over: String::from_utf8_lossy(&carry_over).into_owned(),
        first_chunk_size: first_size,
    };

    batch.updated_watermarks.push(FileWatermarkState {
        file_key: stream.file_key.clone(),
        harness: stream.harness.clone(),
        session_id: stream.session_id.clone(),
        generation,
        acked_offset: final_acked_offset,
        cursor_token: Some(next_cursor.encode()),
        prefix_4k_sha256: Some(current_prefix_hash),
        last_mtime_ns: max_mtime_ns,
        last_size: total_size,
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
) -> (u64, usize, u64, Vec<u8>) {
    let Some(wm) = existing else {
        return (1, 0, 0, Vec::new());
    };

    let Some(cursor) = prev_cursor else {
        return (wm.generation + 1, 0, 0, Vec::new());
    };

    let mut rewritten = total_size < wm.last_size;
    if !rewritten && cursor.first_chunk_size > 0 {
        if let Some(prev_hash) = wm.prefix_4k_sha256.as_deref().filter(|s| !s.is_empty()) {
            let prev_prefix_len = usize::try_from(cursor.first_chunk_size)
                .unwrap_or(TRACE_PREFIX_HASH_BYTES)
                .min(TRACE_PREFIX_HASH_BYTES);
            if first_prefix_buf.len() < prev_prefix_len {
                rewritten = true;
            } else {
                let prev_slice_hash = compute_sha256_hex(&first_prefix_buf[..prev_prefix_len]);
                rewritten = prev_slice_hash != prev_hash;
            }
        }
    }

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
