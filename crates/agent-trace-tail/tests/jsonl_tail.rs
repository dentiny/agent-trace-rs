use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;

use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};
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
    for wm in batch1.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    // 2. Append remainder of second line + third complete line -> same generation.
    {
        let mut f = OpenOptions::new().append(true).open(&trace_file).unwrap();
        f.write_all(b"tial\":true}\n{\"step\":3}\n").unwrap();
    }
    let streams2 = discover_streams(Some(dir.path()), Some("grok-bot"), None).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 2);
    assert_eq!(batch2.lines[0].generation, 1);
    assert_eq!(batch2.lines[0].line, r#"{"step":2,"partial":true}"#);
    assert_eq!(batch2.lines[1].generation, 1);
    assert_eq!(batch2.lines[1].line, r#"{"step":3}"#);
    for wm in batch2.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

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
fn custom_harness_without_root_dir_returns_invalid_input() {
    let err =
        discover_streams(None, Some("grok-bot"), Some(std::path::Path::new("/tmp"))).unwrap_err();
    assert!(err.to_string().contains("root_dir is required"));
}
