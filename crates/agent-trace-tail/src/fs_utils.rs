//! Filesystem metadata, range-reading, and SHA-256 hashing utilities.

use std::fmt::Write as _;
use std::fs::{self, File, Metadata};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use crate::error::{Result, TailError};
use crate::types::{DiscoveredTraceStream, TRACE_JSONL_SUFFIX};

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
}
