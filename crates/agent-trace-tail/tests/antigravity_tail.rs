use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;

use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};
use tempfile::TempDir;

#[test]
fn antigravity_chunk_directory_stitches_cross_chunk_lines_appends_and_detects_rewrites() {
    let home = TempDir::new().unwrap();
    let chunks_dir = home
        .path()
        .join(".gemini/antigravity/sess-ag-1/chunks/transcript_full");
    fs::create_dir_all(&chunks_dir).unwrap();

    let chunk1 = chunks_dir.join("0001.jsonl");
    let chunk2 = chunks_dir.join("0002.jsonl");

    // Chunk 1 ends mid-line; chunk 2 completes that line and leaves a partial trailing line.
    fs::write(
        &chunk1,
        "{\"role\":\"user\",\"parts\":[{\"text\":\"hello\"}]}\n{\"role\":\"model\",\"parts\":[{\"text\":\"split",
    )
    .unwrap();
    fs::write(&chunk2, "-line\"}]}\n{\"role\":\"user\"").unwrap();

    // Auto-discovery via home_dir discovers the directory as a single stream.
    let streams = discover_streams(None, None, Some(home.path())).unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].harness, "antigravity");
    assert_eq!(streams[0].session_id, "sess-ag-1");
    assert!(streams[0].path.is_dir());

    // Pass 1: emits line 1 + stitched cross-chunk line 2; holds back partial line 3.
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let batch1 = read_deltas(&streams, &watermarks).unwrap();
    assert_eq!(batch1.lines.len(), 2);
    assert_eq!(batch1.lines[0].generation, 1);
    assert_eq!(
        batch1.lines[0].line,
        r#"{"role":"user","parts":[{"text":"hello"}]}"#
    );
    assert_eq!(
        batch1.lines[1].line,
        r#"{"role":"model","parts":[{"text":"split-line"}]}"#
    );
    assert_eq!(batch1.updated_watermarks.len(), 1);
    assert!(batch1.updated_watermarks[0]
        .cursor_token
        .as_deref()
        .is_some_and(|t| t.starts_with("v1:")));
    for wm in batch1.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    // Pass 2: finish the partial line in chunk 2 and append a new chunk 3.
    {
        let mut f = OpenOptions::new().append(true).open(&chunk2).unwrap();
        writeln!(f, ",\"parts\":[{{\"text\":\"finished\"}}]}}").unwrap();
    }
    let chunk3 = chunks_dir.join("0003.jsonl");
    fs::write(
        &chunk3,
        "{\"role\":\"model\",\"parts\":[{\"text\":\"from-chunk-3\"}]}\n",
    )
    .unwrap();

    let streams2 = discover_streams(None, Some("antigravity"), Some(home.path())).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 2);
    assert_eq!(batch2.lines[0].generation, 1);
    assert_eq!(
        batch2.lines[0].line,
        r#"{"role":"user","parts":[{"text":"finished"}]}"#
    );
    assert_eq!(
        batch2.lines[1].line,
        r#"{"role":"model","parts":[{"text":"from-chunk-3"}]}"#
    );
    for wm in batch2.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    // Pass 3: unchanged directory hits fast-path skip.
    let streams3 = discover_streams(None, Some("antigravity"), Some(home.path())).unwrap();
    let batch3 = read_deltas(&streams3, &watermarks).unwrap();
    assert!(batch3.lines.is_empty());
    assert!(batch3.updated_watermarks.is_empty());

    // Pass 4: rewrite chunk 1 prefix (preserving length) -> bumps generation to 2 and re-reads all.
    fs::write(
        &chunk1,
        "{\"role\":\"user\",\"parts\":[{\"text\":\"HELLO\"}]}\n{\"role\":\"model\",\"parts\":[{\"text\":\"split",
    )
    .unwrap();
    let streams4 = discover_streams(None, Some("antigravity"), Some(home.path())).unwrap();
    let batch4 = read_deltas(&streams4, &watermarks).unwrap();
    assert_eq!(batch4.lines.len(), 4);
    assert!(batch4.lines.iter().all(|l| l.generation == 2));
    assert_eq!(
        batch4.lines[0].line,
        r#"{"role":"user","parts":[{"text":"HELLO"}]}"#
    );
    assert_eq!(batch4.updated_watermarks[0].generation, 2);
}

#[test]
fn antigravity_falls_back_to_single_file_jsonl_outside_chunk_directories() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("standalone.jsonl");
    fs::write(
        &file,
        "{\"role\":\"user\",\"parts\":[{\"text\":\"solo\"}]}\n",
    )
    .unwrap();

    let streams = discover_streams(Some(dir.path()), Some("antigravity"), None).unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].harness, "antigravity");
    assert_eq!(streams[0].session_id, "standalone");
    assert!(streams[0].path.is_file());

    let batch = read_deltas(&streams, &HashMap::new()).unwrap();
    assert_eq!(batch.lines.len(), 1);
    assert!(batch.lines[0].line.contains("solo"));
}
