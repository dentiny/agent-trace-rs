mod common;

use std::collections::HashMap;
use std::fs;

use agent_trace_tail::{
    discover_streams, read_deltas, read_deltas_with_options, FileWatermarkState, ReadOptions,
    TRACE_PREFIX_HASH_BYTES,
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

#[test]
fn single_file_root_validates_harness_and_jsonl_extension() {
    let dir = TempDir::new().unwrap();
    let jsonl_file = dir.path().join("session.jsonl");
    let zst_file = dir.path().join("session.jsonl.zst");
    fs::write(&jsonl_file, "{\"step\":1}\n").unwrap();
    fs::write(&zst_file, b"compressed").unwrap();

    let err_no_harness = discover_streams(Some(&jsonl_file), None, None).unwrap_err();
    assert!(err_no_harness.to_string().contains("harness is required"));

    let err_bad_ext = discover_streams(Some(&zst_file), Some("grok-bot"), None).unwrap_err();
    assert!(err_bad_ext.to_string().contains(".jsonl"));
}

#[test]
fn vanished_file_is_skipped_without_failing_remaining_streams() {
    let dir = TempDir::new().unwrap();
    let gone_file = dir.path().join("a_vanished.jsonl");
    let kept_file = dir.path().join("b_kept.jsonl");
    fs::write(&gone_file, "{\"id\":1}\n").unwrap();
    fs::write(&kept_file, "{\"id\":2}\n").unwrap();

    let streams = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    assert_eq!(streams.len(), 2);

    // Simulate TOCTOU race: file removed between discovery and delta read.
    fs::remove_file(&gone_file).unwrap();

    let batch = read_deltas(&streams, &HashMap::new()).unwrap();
    assert_eq!(batch.lines.len(), 1);
    assert_eq!(batch.lines[0].session_id, "b_kept");
    assert_eq!(batch.lines[0].line, r#"{"id":2}"#);
    assert_eq!(batch.updated_watermarks.len(), 1);
    assert_eq!(batch.updated_watermarks[0].session_id, "b_kept");
}

#[test]
fn read_options_bounds_per_stream_and_total_bytes_without_stalling_oversized_lines() {
    let dir = TempDir::new().unwrap();
    let file_a = dir.path().join("a_stream.jsonl");
    let file_b = dir.path().join("b_stream.jsonl");

    // Stream A has a 3-line payload including one oversized line (> 20 bytes cap).
    let line_a1 = r#"{"a":1}"#;
    let line_a2 = format!("{{\"a\":2,\"big\":\"{}\"}}", "z".repeat(48));
    let line_a3 = r#"{"a":3}"#;
    fs::write(&file_a, format!("{line_a1}\n{line_a2}\n{line_a3}\n")).unwrap();
    fs::write(&file_b, "{\"b\":1}\n{\"b\":2}\n").unwrap();

    let streams = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let opts = ReadOptions {
        max_bytes_per_stream: Some(16),
        max_total_bytes: Some(24),
    };

    let mut by_session: HashMap<String, Vec<String>> = HashMap::new();
    let mut passes = 0usize;
    for _ in 0..10 {
        let batch = read_deltas_with_options(&streams, &watermarks, &opts).unwrap();
        if batch.is_empty() {
            break;
        }
        passes += 1;
        for line in &batch.lines {
            by_session
                .entry(line.session_id.clone())
                .or_default()
                .push(line.line.clone());
        }
        common::apply_watermarks(&mut watermarks, &batch);
    }

    assert!(passes >= 3, "expected multi-pass catch-up, got {passes}");
    assert_eq!(
        by_session.get("a_stream").unwrap(),
        &vec![line_a1.to_owned(), line_a2, line_a3.to_owned()]
    );
    assert_eq!(
        by_session.get("b_stream").unwrap(),
        &vec![r#"{"b":1}"#.to_owned(), r#"{"b":2}"#.to_owned()]
    );
    // Final pass with unchanged files is a no-op.
    assert!(read_deltas_with_options(&streams, &watermarks, &opts)
        .unwrap()
        .is_empty());
}
