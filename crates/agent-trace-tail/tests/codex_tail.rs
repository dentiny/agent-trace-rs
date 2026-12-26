use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;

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
    for wm in batch1.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    // Append to rollout file and verify only the newly appended line is emitted.
    {
        let mut f = OpenOptions::new().append(true).open(&rollout_file).unwrap();
        writeln!(
            f,
            "{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\"}}}}"
        )
        .unwrap();
    }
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
