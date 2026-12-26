//! Pure byte-stream JSONL framing with cross-chunk carry-over and partial-line holdback.

use crate::types::{DiscoveredTraceStream, TraceDeltaLine};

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
    while let Some(rel_nl) = delta_buf[line_start..].iter().position(|&b| b == b'\n') {
        let pos = line_start + rel_nl;
        let raw_len = rel_nl + 1;
        let carry_bytes = carry_over.len();
        let total_bytes = u64::try_from(raw_len + carry_bytes).unwrap_or(u64::MAX);

        let line = if carry_over.is_empty() {
            let mut slice = &delta_buf[line_start..pos];
            if slice.last() == Some(&b'\r') {
                slice = &slice[..slice.len() - 1];
            }
            if slice.is_empty() {
                None
            } else {
                Some(String::from_utf8_lossy(slice).into_owned())
            }
        } else {
            let mut line_bytes = std::mem::take(carry_over);
            line_bytes.extend_from_slice(&delta_buf[line_start..pos]);
            if line_bytes.last() == Some(&b'\r') {
                line_bytes.pop();
            }
            if line_bytes.is_empty() {
                None
            } else {
                Some(
                    String::from_utf8(line_bytes)
                        .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
                )
            }
        };

        if let Some(line) = line {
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
    use std::path::PathBuf;

    use super::*;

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
