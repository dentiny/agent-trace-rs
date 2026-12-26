mod common;

use std::collections::HashMap;
use std::fs;

use agent_trace_tail::{
    discover_streams, read_deltas, FileWatermarkState, TRACE_PREFIX_HASH_BYTES,
};
use tempfile::TempDir;

#[test]
fn generic_jsonl_lifecycle_initial_append_holdback_and_rewrite() {
    let dir = TempDir::new().unwrap();
    let trace_file = dir.path().join("grok_run_1.jsonl");
    fs::write(&trace_file, "{\"step\":1}\n{\"step\":2,\"par").unwrap();

    // 1. Initial read: emits complete first line, holds back incomplete second line.
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let streams = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].harness, "grok-bot");
    assert_eq!(streams[0].session_id, "grok_run_1");

    let batch1 = read_deltas(&streams, &watermarks).unwrap();
    assert_eq!(batch1.lines.len(), 1);
    assert_eq!(batch1.lines[0].generation, 1);
    assert_eq!(batch1.lines[0].line_offset, 0);
    assert_eq!(batch1.lines[0].line, r#"{"step":1}"#);
    common::apply_watermarks(&mut watermarks, &batch1);

    // 2. Append remainder of second line + third complete line -> same generation.
    common::append_bytes(&trace_file, b"tial\":true}\n{\"step\":3}\n");
    let streams2 = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 2);
    assert_eq!(batch2.lines[0].generation, 1);
    assert_eq!(batch2.lines[0].line, r#"{"step":2,"partial":true}"#);
    assert_eq!(batch2.lines[1].generation, 1);
    assert_eq!(batch2.lines[1].line, r#"{"step":3}"#);
    common::apply_watermarks(&mut watermarks, &batch2);

    // 3. Re-reading when unchanged produces empty batch (fast-path skip).
    let streams3 = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let batch3 = read_deltas(&streams3, &watermarks).unwrap();
    assert!(batch3.is_empty());

    // 4. Rewrite file with longer content but modified 4KB prefix -> generation bumps to 2.
    fs::write(
        &trace_file,
        "{\"step\":\"rewritten_line_1\"}\n{\"step\":\"rewritten_line_2_much_longer\"}\n",
    )
    .unwrap();
    let streams4 = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let batch4 = read_deltas(&streams4, &watermarks).unwrap();
    assert_eq!(batch4.lines.len(), 2);
    assert_eq!(batch4.lines[0].generation, 2);
    assert_eq!(batch4.lines[0].line_offset, 0);
    assert_eq!(batch4.lines[0].line, r#"{"step":"rewritten_line_1"}"#);
    assert_eq!(batch4.lines[1].generation, 2);
}

#[test]
fn large_file_over_4kb_reuses_prefix_reads_incrementally_and_detects_prefix_rewrite() {
    let dir = TempDir::new().unwrap();
    let trace_file = dir.path().join("large_run.jsonl");

    // Build an initial file comfortably larger than TRACE_PREFIX_HASH_BYTES (4096 bytes).
    let padding = "x".repeat(TRACE_PREFIX_HASH_BYTES + 256);
    let line1 = format!("{{\"id\":1,\"pad\":\"{padding}\"}}");
    let line2 = r#"{"id":2,"msg":"after-4kb-boundary"}"#;
    fs::write(&trace_file, format!("{line1}\n{line2}\n")).unwrap();
    assert!(fs::metadata(&trace_file).unwrap().len() > TRACE_PREFIX_HASH_BYTES as u64);

    // 1. Initial read from offset 0 reuses the 4KB prefix buffer and reads the remainder cleanly.
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let streams1 = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let batch1 = read_deltas(&streams1, &watermarks).unwrap();
    assert_eq!(batch1.lines.len(), 2);
    assert_eq!(batch1.lines[0].line, line1);
    assert_eq!(batch1.lines[1].line, line2);
    assert_eq!(batch1.lines[0].generation, 1);
    common::apply_watermarks(&mut watermarks, &batch1);

    // 2. Append beyond 4KB -> O(1) prefix hash match, keeps generation 1, reads only line 3.
    let line3 = r#"{"id":3,"msg":"appended"}"#;
    common::append_bytes(&trace_file, format!("{line3}\n").as_bytes());
    let streams2 = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 1);
    assert_eq!(batch2.lines[0].generation, 1);
    assert_eq!(batch2.lines[0].line, line3);
    common::apply_watermarks(&mut watermarks, &batch2);

    // 3. Modify a byte inside the first 4KB (keeping total file size larger) -> generation 2.
    let rewritten_line1 = format!("{{\"id\":9,\"pad\":\"{padding}\"}}");
    fs::write(
        &trace_file,
        format!("{rewritten_line1}\n{line2}\n{line3}\n"),
    )
    .unwrap();
    let streams3 = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let batch3 = read_deltas(&streams3, &watermarks).unwrap();
    assert_eq!(batch3.lines.len(), 3);
    assert!(batch3.lines.iter().all(|l| l.generation == 2));
    assert_eq!(batch3.lines[0].line, rewritten_line1);
}

#[test]
fn custom_harness_without_root_dir_returns_invalid_input() {
    let err =
        discover_streams(None, Some("grok-bot"), Some(std::path::Path::new("/tmp"))).unwrap_err();
    assert!(err.to_string().contains("root_dir is required"));
}
