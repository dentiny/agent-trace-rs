mod common;

use std::collections::HashMap;
use std::fs;

use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};
use tempfile::TempDir;

#[test]
fn codex_discovers_default_home_extracts_uuid_and_reads_incremental_deltas() {
    let home = TempDir::new().unwrap();
    let day_dir = home.path().join(".codex/sessions/2026/03/20");
    fs::create_dir_all(&day_dir).unwrap();

    let session_uuid = "0195b3c4-1234-7abc-8def-0123456789ab";
    let rollout_file = day_dir.join(format!("rollout-2026-03-20T10-00-00-{session_uuid}.jsonl"));
    let plain_file = day_dir.join("adhoc.jsonl");
    let ignored_file = day_dir.join("index.json");

    fs::write(
        &rollout_file,
        "{\"type\":\"session_meta\",\"payload\":{\"cwd\":\"/tmp/repo\"}}\n",
    )
    .unwrap();
    fs::write(
        &plain_file,
        "{\"type\":\"response_item\",\"payload\":{\"type\":\"message\",\"role\":\"user\",\"content\":\"hi\"}}\n",
    )
    .unwrap();
    fs::write(&ignored_file, "{}\n").unwrap();

    // Auto-discovery across built-in harnesses via home_dir.
    let streams = discover_streams(None, None, Some(home.path())).unwrap();
    assert_eq!(streams.len(), 2);
    assert!(streams.iter().all(|s| s.harness == "codex"));

    let session_ids: Vec<&str> = streams.iter().map(|s| s.session_id.as_str()).collect();
    assert_eq!(session_ids, vec![session_uuid, "adhoc"]);

    // Initial delta read.
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let batch1 = read_deltas(&streams, &watermarks).unwrap();
    assert_eq!(batch1.lines.len(), 2);
    assert_eq!(batch1.updated_watermarks.len(), 2);
    common::apply_watermarks(&mut watermarks, &batch1);

    // Append to rollout file and verify only the newly appended line is emitted.
    common::append_bytes(
        &rollout_file,
        b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\"}}\n",
    );
    let streams2 = discover_streams(None, Some("codex"), Some(home.path())).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 1);
    assert_eq!(batch2.lines[0].session_id, session_uuid);
    assert!(batch2.lines[0].line.contains("token_count"));
}

#[test]
fn codex_explicit_root_dir_discovers_directly() {
    let dir = TempDir::new().unwrap();
    let uuid = "123e4567-e89b-12d3-a456-426614174000";
    let file = dir.path().join(format!("rollout-{uuid}.jsonl"));
    fs::write(&file, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();

    let streams = discover_streams(Some(dir.path()), Some("codex"), None).unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].harness, "codex");
    assert_eq!(streams[0].session_id, uuid);
}

#[test]
fn codex_single_file_root_discovers_only_target_session_and_resumes() {
    let dir = TempDir::new().unwrap();
    let target_uuid = "01a295a5-113b-7663-8592-11d9a028de20";
    let target_file = dir
        .path()
        .join(format!("rollout-2026-12-20T14-49-12-{target_uuid}.jsonl"));
    let sibling_file = dir
        .path()
        .join("rollout-2026-12-20T13-15-48-01a2954f-8e1b-7b00-a42e-111caac795ed.jsonl");

    fs::write(&target_file, "{\"type\":\"session_meta\",\"payload\":{}}\n").unwrap();
    fs::write(
        &sibling_file,
        "{\"type\":\"session_meta\",\"payload\":{\"ignored\":true}}\n",
    )
    .unwrap();

    let streams = discover_streams(Some(&target_file), Some("codex"), None).unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].harness, "codex");
    assert_eq!(streams[0].session_id, target_uuid);

    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let batch1 = read_deltas(&streams, &watermarks).unwrap();
    assert_eq!(batch1.lines.len(), 1);
    assert_eq!(batch1.lines[0].session_id, target_uuid);
    common::apply_watermarks(&mut watermarks, &batch1);

    // Sibling append is ignored; target append is read incrementally.
    common::append_bytes(&sibling_file, b"{\"type\":\"event_msg\",\"payload\":{}}\n");
    common::append_bytes(
        &target_file,
        b"{\"type\":\"event_msg\",\"payload\":{\"type\":\"token_count\"}}\n",
    );
    let streams2 = discover_streams(Some(&target_file), Some("codex"), None).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 1);
    assert!(batch2.lines[0].line.contains("token_count"));
}
