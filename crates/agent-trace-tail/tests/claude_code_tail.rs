mod common;

use std::collections::HashMap;
use std::fs;

use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};
use tempfile::TempDir;

#[test]
fn claude_code_discovers_default_home_and_groups_subagents_under_parent_session() {
    let home = TempDir::new().unwrap();
    let proj_dir = home.path().join(".claude/projects/demo-repo");
    let subagents_dir = proj_dir.join("sess-123/subagents");
    fs::create_dir_all(&subagents_dir).unwrap();

    let main_file = proj_dir.join("sess-123.jsonl");
    let sub_file = subagents_dir.join("agent-a.jsonl");
    let ignored_file = proj_dir.join("notes.txt");

    fs::write(
        &main_file,
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"hi\"}}\n",
    )
    .unwrap();
    fs::write(
        &sub_file,
        "{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":\"sub\"}}\n",
    )
    .unwrap();
    fs::write(&ignored_file, "ignore me\n").unwrap();

    // Auto-discovery across built-in harnesses using home_dir.
    let auto_streams = discover_streams(None, None, Some(home.path())).unwrap();
    assert_eq!(auto_streams.len(), 2);
    assert!(auto_streams.iter().all(|s| s.harness == "claude-code"));
    assert!(auto_streams.iter().all(|s| s.session_id == "sess-123"));

    // Filtered discovery via harness name with default home root.
    let filtered = discover_streams(None, Some("claude-code"), Some(home.path())).unwrap();
    assert_eq!(filtered.len(), 2);

    // Read initial deltas from both main and subagent streams.
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let batch1 = read_deltas(&filtered, &watermarks).unwrap();
    assert_eq!(batch1.lines.len(), 2);
    assert!(batch1.lines.iter().all(|l| l.session_id == "sess-123"));
    assert_eq!(batch1.updated_watermarks.len(), 2);
    common::apply_watermarks(&mut watermarks, &batch1);

    // Append to subagent file only and verify incremental read emits just that line.
    common::append_bytes(
        &sub_file,
        b"{\"type\":\"assistant\",\"message\":{\"role\":\"assistant\",\"content\":\"sub-2\"}}\n",
    );
    let filtered2 = discover_streams(None, Some("claude-code"), Some(home.path())).unwrap();
    let batch2 = read_deltas(&filtered2, &watermarks).unwrap();
    assert_eq!(batch2.lines.len(), 1);
    assert_eq!(batch2.lines[0].session_id, "sess-123");
    assert!(batch2.lines[0].line.contains("sub-2"));
}

#[test]
fn claude_code_explicit_root_dir_discovers_directly() {
    let dir = TempDir::new().unwrap();
    let session_file = dir.path().join("explicit-sess.jsonl");
    fs::write(&session_file, "{\"type\":\"summary\",\"summary\":\"ok\"}\n").unwrap();

    let streams = discover_streams(Some(dir.path()), Some("claude-code"), None).unwrap();
    assert_eq!(streams.len(), 1);
    assert_eq!(streams[0].harness, "claude-code");
    assert_eq!(streams[0].session_id, "explicit-sess");

    let alias_streams = discover_streams(Some(dir.path()), Some("claude_code"), None).unwrap();
    assert_eq!(alias_streams, streams);
}

#[test]
fn claude_code_single_file_root_supports_main_and_subagent_files() {
    let dir = TempDir::new().unwrap();
    let subagents_dir = dir.path().join("sess-parent/subagents");
    fs::create_dir_all(&subagents_dir).unwrap();

    let main_file = dir.path().join("sess-parent.jsonl");
    let sibling_file = dir.path().join("sess-other.jsonl");
    let sub_file = subagents_dir.join("agent-1.jsonl");
    fs::write(&main_file, "{\"type\":\"user\"}\n").unwrap();
    fs::write(&sibling_file, "{\"type\":\"user\"}\n").unwrap();
    fs::write(&sub_file, "{\"type\":\"assistant\"}\n").unwrap();

    let main_streams = discover_streams(Some(&main_file), Some("claude-code"), None).unwrap();
    assert_eq!(main_streams.len(), 1);
    assert_eq!(main_streams[0].harness, "claude-code");
    assert_eq!(main_streams[0].session_id, "sess-parent");

    let sub_streams = discover_streams(Some(&sub_file), Some("claude-code"), None).unwrap();
    assert_eq!(sub_streams.len(), 1);
    assert_eq!(sub_streams[0].harness, "claude-code");
    assert_eq!(sub_streams[0].session_id, "sess-parent");
}
