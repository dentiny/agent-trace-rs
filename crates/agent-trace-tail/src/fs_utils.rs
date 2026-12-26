//! Shared filesystem, SHA-256 hashing, and JSONL line-splitting utilities.

use std::fmt::Write as _;
use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::error::{Result, TailError};
use crate::types::{DiscoveredTraceStream, TraceDeltaLine, TRACE_JSONL_SUFFIX};

/// Strip trailing `.jsonl` from a filename if present.
pub(crate) fn strip_jsonl_suffix(filename: &str) -> &str {
    filename
        .strip_suffix(TRACE_JSONL_SUFFIX)
        .unwrap_or(filename)
}

/// Compute lowercase hex-encoded SHA-256 digest of `data`.
pub(crate) fn compute_sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Read byte range `[start_offset, end_offset)` from an open file handle.
pub(crate) fn read_file_range(
    file: &mut File,
    start_offset: u64,
    end_offset: u64,
) -> Result<Vec<u8>> {
    if end_offset <= start_offset {
        return Ok(Vec::new());
    }
    let to_read = usize::try_from(end_offset - start_offset).unwrap_or(usize::MAX);
    file.seek(SeekFrom::Start(start_offset))?;
    let mut buffer = Vec::with_capacity(to_read);
    file.take(end_offset - start_offset)
        .read_to_end(&mut buffer)?;
    Ok(buffer)
}

/// Extract modification time in Unix epoch nanoseconds from filesystem metadata.
pub(crate) fn metadata_mtime_ns(meta: &Metadata) -> i64 {
    let Ok(modified) = meta.modified() else {
        return 0;
    };
    match modified.duration_since(UNIX_EPOCH) {
        Ok(dur) => i64::try_from(dur.as_nanos()).unwrap_or(i64::MAX),
        Err(err) => {
            let neg = i64::try_from(err.duration().as_nanos()).unwrap_or(i64::MAX);
            -neg
        }
    }
}

/// Canonicalize `dir` and verify it exists and is a directory.
pub(crate) fn resolve_existing_dir(dir: &Path) -> Result<PathBuf> {
    let canonical =
        fs::canonicalize(dir).map_err(|_| TailError::RootNotFound(dir.to_path_buf()))?;
    if !canonical.is_dir() {
        return Err(TailError::RootNotFound(canonical));
    }
    Ok(canonical)
}

/// Build a [`DiscoveredTraceStream`] for a single JSONL file, returning `None` if it vanished.
pub(crate) fn try_build_single_file_stream(
    harness: &str,
    session_id: String,
    file_path: &Path,
) -> Option<DiscoveredTraceStream> {
    let meta = fs::metadata(file_path).ok()?;
    let canonical = fs::canonicalize(file_path).ok()?;
    let file_key = canonical.to_string_lossy().into_owned();
    Some(DiscoveredTraceStream {
        file_key,
        harness: harness.to_owned(),
        session_id,
        path: canonical,
        size_bytes: meta.len(),
        mtime_ns: metadata_mtime_ns(&meta),
    })
}

/// Split `delta_buf` on `\n`, prepending and clearing `carry_over` on the first complete line.
///
/// Returns the number of consumed bytes (up to and including the last `\n`). Any trailing bytes
/// after the last `\n` are left unconsumed so partial lines are held back until completed.
pub(crate) fn emit_complete_jsonl_lines(
    stream: &DiscoveredTraceStream,
    generation: u64,
    base_offset: u64,
    delta_buf: &[u8],
    carry_over: &mut Vec<u8>,
    out_lines: &mut Vec<TraceDeltaLine>,
) -> usize {
    let mut line_start = 0usize;
    for (pos, &byte) in delta_buf.iter().enumerate() {
        if byte != b'\n' {
            continue;
        }
        let raw_len = pos - line_start + 1;
        let carry_bytes = carry_over.len();
        let total_bytes = u64::try_from(raw_len + carry_bytes).unwrap_or(u64::MAX);

        let mut line_bytes = if carry_over.is_empty() {
            Vec::with_capacity(pos - line_start)
        } else {
            std::mem::take(carry_over)
        };
        line_bytes.extend_from_slice(&delta_buf[line_start..pos]);
        if line_bytes.last() == Some(&b'\r') {
            line_bytes.pop();
        }

        if !line_bytes.is_empty() {
            let line = String::from_utf8_lossy(&line_bytes).into_owned();
            let line_offset = base_offset
                .saturating_add(u64::try_from(line_start).unwrap_or(u64::MAX))
                .saturating_sub(u64::try_from(carry_bytes).unwrap_or(u64::MAX));
            out_lines.push(TraceDeltaLine {
                file_key: stream.file_key.clone(),
                harness: stream.harness.clone(),
                session_id: stream.session_id.clone(),
                generation,
                line_offset,
                line_bytes: total_bytes,
                line,
            });
        }
        line_start = pos + 1;
    }
    line_start
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_matches_known_vector() {
        assert_eq!(
            compute_sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            compute_sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }

    #[test]
    fn emit_complete_jsonl_lines_stitches_carry_over_and_holds_back_partial_tail() {
        let stream = DiscoveredTraceStream {
            file_key: "/tmp/a.jsonl".to_owned(),
            harness: "generic".to_owned(),
            session_id: "s1".to_owned(),
            path: PathBuf::from("/tmp/a.jsonl"),
            size_bytes: 0,
            mtime_ns: 0,
        };
        let mut carry = b"{\"a\":".to_vec();
        let mut out = Vec::new();
        let buf = b"1}\r\n\n{\"b\":2}\n{\"partial\":";

        let consumed = emit_complete_jsonl_lines(&stream, 1, 5, buf, &mut carry, &mut out);
        assert_eq!(consumed, 13);
        assert!(carry.is_empty());
        assert_eq!(out.len(), 2);

        assert_eq!(out[0].line, r#"{"a":1}"#);
        assert_eq!(out[0].line_offset, 0);
        assert_eq!(out[0].line_bytes, 9);

        assert_eq!(out[1].line, r#"{"b":2}"#);
        assert_eq!(out[1].line_offset, 10);
        assert_eq!(out[1].line_bytes, 8);
    }
}
