//! Filesystem metadata, range-reading, prefix-hash verification, and session-ID helpers.

use std::fs::{self, DirEntry, File, FileType, Metadata};
use std::io::{BufRead, BufReader, ErrorKind, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::error::{Result, TailError};
use crate::types::{DiscoveredTraceStream, TRACE_JSONL_SUFFIX, TRACE_PREFIX_HASH_BYTES};

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

/// Returns `true` when an I/O error can be skipped gracefully during discovery or tailing.
pub(crate) fn is_skippable_fs_err(err: &std::io::Error) -> bool {
    matches!(
        err.kind(),
        ErrorKind::NotFound | ErrorKind::PermissionDenied
    )
}

/// Open `path` and fetch its metadata, returning `Ok(None)` if the file vanished concurrently.
pub(crate) fn open_if_exists(path: &Path) -> Result<Option<(File, Metadata)>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err.into()),
    };
    match file.metadata() {
        Ok(meta) => Ok(Some((file, meta))),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(None),
        Err(err) => Err(err.into()),
    }
}

/// List directory entries with their file types, skipping vanished or unreadable paths.
pub(crate) fn read_dir_entries(dir: &Path) -> Result<Vec<(DirEntry, FileType)>> {
    let entries = match fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(err) if is_skippable_fs_err(&err) => return Ok(Vec::new()),
        Err(err) => return Err(err.into()),
    };
    let mut out = Vec::new();
    for entry_res in entries {
        let entry = match entry_res {
            Ok(entry) => entry,
            Err(err) if is_skippable_fs_err(&err) => continue,
            Err(err) => return Err(err.into()),
        };
        let file_type = match entry.file_type() {
            Ok(ft) => ft,
            Err(err) if is_skippable_fs_err(&err) => continue,
            Err(err) => return Err(err.into()),
        };
        out.push((entry, file_type));
    }
    Ok(out)
}

/// Strip trailing `.jsonl` from a filename if present.
pub(crate) fn strip_jsonl_suffix(filename: &str) -> &str {
    filename
        .strip_suffix(TRACE_JSONL_SUFFIX)
        .unwrap_or(filename)
}

/// Extract a default session ID from `rel_parts` (or `file_path`'s filename) without `.jsonl`.
pub(crate) fn default_session_id(file_path: &Path, rel_parts: &[String]) -> String {
    if let Some(last) = rel_parts.last() {
        return strip_jsonl_suffix(last).to_owned();
    }
    let filename = file_path
        .file_name()
        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    strip_jsonl_suffix(&filename).to_owned()
}

/// Compute lowercase hex-encoded SHA-256 digest of `data`.
pub(crate) fn compute_sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push(char::from(HEX_DIGITS[usize::from(byte >> 4)]));
        hex.push(char::from(HEX_DIGITS[usize::from(byte & 0x0f)]));
    }
    hex
}

/// Check whether `prefix_buf` still matches a previously persisted 4KB prefix SHA-256.
///
/// Reuses `current_prefix_hash` directly when `prev_prefix_len == prefix_buf.len()` to avoid
/// hashing the same 4KB prefix twice.
pub(crate) fn prefix_matches_previous(
    prefix_buf: &[u8],
    current_prefix_hash: &str,
    prev_size: u64,
    prev_hash: Option<&str>,
) -> bool {
    if prev_size == 0 {
        return true;
    }
    let Some(expected_hash) = prev_hash.filter(|s| !s.is_empty()) else {
        return true;
    };
    let prev_prefix_len = usize::try_from(prev_size)
        .unwrap_or(TRACE_PREFIX_HASH_BYTES)
        .min(TRACE_PREFIX_HASH_BYTES);
    if prefix_buf.len() < prev_prefix_len {
        return false;
    }
    if prev_prefix_len == prefix_buf.len() {
        return current_prefix_hash == expected_hash;
    }
    compute_sha256_hex(&prefix_buf[..prev_prefix_len]) == expected_hash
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

/// Read `[start_offset, target_end)` while reusing an already-read `prefix_buf` from offset 0.
///
/// When `max_bytes` is `Some(cap)` and the unread range exceeds `cap`, reads up to
/// `start_offset + cap`. If that window contains no `\n` and more bytes exist before `file_size`,
/// scans forward until the first `\n` (or `file_size`) so an oversized single JSONL line never
/// stalls the stream.
pub(crate) fn read_bounded_delta_reusing_prefix(
    file: &mut File,
    start_offset: u64,
    file_size: u64,
    prefix_buf: Vec<u8>,
    max_bytes: Option<u64>,
) -> Result<(Vec<u8>, bool)> {
    let unread = file_size.saturating_sub(start_offset);
    let (read_end, mut hit_cap) = match max_bytes {
        Some(cap) if unread > cap => (start_offset.saturating_add(cap), true),
        _ => (file_size, false),
    };

    let mut buf = read_delta_reusing_prefix(file, start_offset, read_end, prefix_buf)?;

    if hit_cap && !buf.contains(&b'\n') {
        file.seek(SeekFrom::Start(read_end))?;
        let extra = BufReader::new(file.take(file_size - read_end)).read_until(b'\n', &mut buf)?;
        hit_cap = read_end.saturating_add(u64::try_from(extra).unwrap_or(u64::MAX)) < file_size;
    }

    Ok((buf, hit_cap))
}

/// Read `[start_offset, end_offset)` while reusing an already-read `prefix_buf` from offset 0.
///
/// When `start_offset == 0`, avoids seeking back to 0 and re-reading the first 4KB.
pub(crate) fn read_delta_reusing_prefix(
    file: &mut File,
    start_offset: u64,
    end_offset: u64,
    mut prefix_buf: Vec<u8>,
) -> Result<Vec<u8>> {
    if start_offset == 0 {
        let already_read = u64::try_from(prefix_buf.len()).unwrap_or(u64::MAX);
        if end_offset <= already_read {
            let keep = usize::try_from(end_offset).unwrap_or(prefix_buf.len());
            prefix_buf.truncate(keep);
            return Ok(prefix_buf);
        }
        let remaining = end_offset - already_read;
        let reserve = usize::try_from(remaining).unwrap_or(usize::MAX);
        prefix_buf.reserve(reserve);
        file.take(remaining).read_to_end(&mut prefix_buf)?;
        return Ok(prefix_buf);
    }
    read_file_range(file, start_offset, end_offset)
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

/// Canonicalize `path` and verify it exists as either a directory or a regular file.
pub(crate) fn resolve_existing_path(path: &Path) -> Result<PathBuf> {
    let canonical =
        fs::canonicalize(path).map_err(|_| TailError::RootNotFound(path.to_path_buf()))?;
    if !canonical.is_dir() && !canonical.is_file() {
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
    fn prefix_matches_previous_handles_equal_and_growing_prefixes() {
        let initial = b"hello";
        let initial_hash = compute_sha256_hex(initial);

        let grown = b"hello world";
        let grown_hash = compute_sha256_hex(grown);
        assert!(prefix_matches_previous(
            grown,
            &grown_hash,
            5,
            Some(&initial_hash)
        ));
        assert!(prefix_matches_previous(
            grown,
            &grown_hash,
            11,
            Some(&grown_hash)
        ));

        let rewritten = b"HELLO world";
        let rewritten_hash = compute_sha256_hex(rewritten);
        assert!(!prefix_matches_previous(
            rewritten,
            &rewritten_hash,
            5,
            Some(&initial_hash)
        ));
    }
}
