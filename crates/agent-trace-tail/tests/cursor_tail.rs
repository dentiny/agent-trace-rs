use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;

use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};
use tempfile::TempDir;

#[test]
fn cursor_discovers_only_agent_transcripts_in_default_layout_and_reads_deltas() {
    let home = TempDir::new().unwrap();
    let transcripts_dir = home
        .path()
        .join(".cursor/projects/my-repo/agent-transcripts");
    let nested_sub_dir = transcripts_dir.join("sess-nested/subagents");
    let non_transcript_dir = home.path().join(".cursor/projects/my-repo/other");
    fs::create_dir_all(&nested_sub_dir).unwrap();
    fs::create_dir_all(&non_transcript_dir).unwrap();

    let flat_file = transcripts_dir.join("sess-flat.jsonl");
    let nested_main = transcripts_dir.join("sess-nested/sess-nested.jsonl");
    let nested_sub = nested_sub_dir.join("worker.jsonl");
    let ignored_jsonl = non_transcript_dir.join("should-skip.jsonl");

    fs::write(
        &flat_file,
        "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();
    fs::write(
        &nested_main,
        "{\"role\":\"user\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"main\"}]}}\n",
    )
    .unwrap();
    fs::write(
        &nested_sub,
        "{\"role\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"sub\"}]}}\n",
    )
    .unwrap();
    fs::write(&ignored_jsonl, "{\"role\":\"user\",\"text\":\"ignored\"}\n").unwrap();

    // Auto-discovery via home_dir finds only files under `agent-transcripts`.
    let streams = discover_streams(None, None, Some(home.path())).unwrap();
    assert_eq!(streams.len(), 3);
    assert!(streams.iter().all(|s| s.harness == "cursor"));

    let session_ids: Vec<&str> = streams.iter().map(|s| s.session_id.as_str()).collect();
    assert_eq!(session_ids, vec!["sess-flat", "sess-nested", "sess-nested"]);

    // Initial delta read across all 3 discovered streams.
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let batch1 = read_deltas(&streams, &watermarks).unwrap();
    assert_eq!(batch1.lines.len(), 3);
    assert_eq!(batch1.updated_watermarks.len(), 3);
    for wm in batch1.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    // Append to flat transcript and confirm only that new line is read.
    {
        let mut f = OpenOptions::new().append(true).open(&flat_file).unwrap();
        writeln!(
            f,
            "{{\"role\":\"assistant\",\"message\":{{\"content\":[{{\"type\":\"text\",\"text\":\"reply\"}}]}}}}"
        )
        .unwrap();
    }
    let streams2 = discover_streams(None, Some("cursor"), Some(home.path())).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 1);
    assert_eq!(batch2.lines[0].session_id, "sess-flat");
    assert!(batch2.lines[0].line.contains("reply"));
}

#[test]
fn cursor_explicit_root_dir_includes_jsonl_without_agent_transcripts_segment() {
    let dir = TempDir::new().unwrap();
    let file = dir.path().join("direct-sess.jsonl");
    fs::write(&file, "{\"role\":\"user\",\"text\":\"direct\"}\n").unwrap();

    let streams = discover_streams(Some(dir.path()), Some("cursor"), None).unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].harness, "cursor");
    assert_eq!(streams[0].session_id, "direct-sess");
}
