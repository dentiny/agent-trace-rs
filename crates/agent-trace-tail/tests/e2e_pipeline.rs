use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use agent_trace_core::{create_normalizer, AtifTrajectory, TrajectoryBuilder};
use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};
use tempfile::TempDir;

fn core_testdata(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../agent-trace-core/testdata")
        .join(rel)
}

#[test]
fn full_home_discovery_tail_and_normalize_matches_all_fixture_trajectories() {
    let home = TempDir::new().unwrap();

    // 1. Claude Code: ~/.claude/projects/<project>/<session>.jsonl
    let claude_dir = home.path().join(".claude/projects/demo-repo");
    fs::create_dir_all(&claude_dir).unwrap();
    fs::copy(
        core_testdata("claude_code/session.jsonl"),
        claude_dir.join("claude_real.jsonl"),
    )
    .unwrap();

    // 2. Codex: ~/.codex/sessions/2026/12/25/rollout-...-<uuid>.jsonl
    let codex_uuid = "0195b3c4-1234-7abc-8def-0123456789ab";
    let codex_dir = home.path().join(".codex/sessions/2026/12/25");
    fs::create_dir_all(&codex_dir).unwrap();
    fs::copy(
        core_testdata("codex/rollout.jsonl"),
        codex_dir.join(format!("rollout-2026-12-25T10-00-00-{codex_uuid}.jsonl")),
    )
    .unwrap();

    // 3. Cursor: ~/.cursor/projects/<project>/agent-transcripts/<session>.jsonl
    let cursor_dir = home
        .path()
        .join(".cursor/projects/demo-repo/agent-transcripts");
    fs::create_dir_all(&cursor_dir).unwrap();
    fs::copy(
        core_testdata("cursor/transcript.jsonl"),
        cursor_dir.join("sess-cursor-real.jsonl"),
    )
    .unwrap();

    // 4. Antigravity: split transcript.jsonl mid-line across two chunks in chunks/transcript_full
    let ag_dir = home
        .path()
        .join(".gemini/antigravity/ag_real/chunks/transcript_full");
    fs::create_dir_all(&ag_dir).unwrap();
    let ag_raw = fs::read(core_testdata("antigravity/transcript.jsonl")).unwrap();
    let split_at = ag_raw.len() / 2;
    fs::write(ag_dir.join("0001.jsonl"), &ag_raw[..split_at]).unwrap();
    fs::write(ag_dir.join("0002.jsonl"), &ag_raw[split_at..]).unwrap();

    // Auto-discover across all 4 built-in harnesses in one call.
    let streams = discover_streams(None, None, Some(home.path())).unwrap();
    assert_eq!(streams.len(), 4);

    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let batch = read_deltas(&streams, &watermarks).unwrap();
    assert_eq!(batch.updated_watermarks.len(), 4);
    for wm in batch.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    // Group delta lines by (harness, session_id) and normalize into ATIF-v1.8 trajectories.
    let mut builders: HashMap<(String, String), TrajectoryBuilder> = HashMap::new();
    for line in &batch.lines {
        let normalizer = create_normalizer(&line.harness);
        let builder = builders
            .entry((line.harness.clone(), line.session_id.clone()))
            .or_insert_with(|| TrajectoryBuilder::new(&line.harness, &line.session_id));
        match normalizer.parse_line(&line.line) {
            Ok(parsed) => builder.push_parsed_line(parsed),
            Err(_) => builder.record_malformed_line(),
        }
    }

    let cases = [
        (
            "claude-code",
            "claude_real",
            "claude_code/expected_trajectory.json",
            0u64,
        ),
        ("codex", codex_uuid, "codex/expected_trajectory.json", 1u64),
        (
            "cursor",
            "sess-cursor-real",
            "cursor/expected_trajectory.json",
            0u64,
        ),
        (
            "antigravity",
            "ag_real",
            "antigravity/expected_trajectory.json",
            0u64,
        ),
    ];

    for (harness, session_id, expected_rel, expected_malformed) in cases {
        let builder = builders
            .get(&(harness.to_owned(), session_id.to_owned()))
            .unwrap_or_else(|| panic!("missing builder for {harness}/{session_id}"));
        assert_eq!(builder.skipped_malformed_lines(), expected_malformed);

        let actual = builder.build_trajectory();
        actual.validate().unwrap();

        let expected_json = fs::read_to_string(core_testdata(expected_rel)).unwrap();
        let mut expected: AtifTrajectory = serde_json::from_str(&expected_json).unwrap();
        expected.session_id = session_id.to_owned();
        assert_eq!(actual, expected, "trajectory mismatch for {harness}");
    }

    // Subsequent poll with unchanged files hits the fast path and produces no deltas.
    let streams2 = discover_streams(None, None, Some(home.path())).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert!(batch2.lines.is_empty());
    assert!(batch2.updated_watermarks.is_empty());
}

#[test]
fn incremental_append_and_rewrite_generation_pipeline() {
    let dir = TempDir::new().unwrap();
    let full_bytes = fs::read(core_testdata("claude_code/session.jsonl")).unwrap();
    let split_at = full_bytes.len() / 2;

    let session_file = dir.path().join("claude_real.jsonl");
    fs::write(&session_file, &full_bytes[..split_at]).unwrap();

    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let mut builder = TrajectoryBuilder::new("claude-code", "claude_real");
    let normalizer = create_normalizer("claude-code");

    // Pass 1: tail partial file (incomplete trailing line held back).
    let streams1 = discover_streams(Some(dir.path()), Some("claude-code"), None).unwrap();
    let batch1 = read_deltas(&streams1, &watermarks).unwrap();
    assert!(!batch1.lines.is_empty());
    for line in &batch1.lines {
        assert_eq!(line.generation, 1);
        builder.push_parsed_line(normalizer.parse_line(&line.line).unwrap());
    }
    for wm in batch1.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    // Pass 2: append remaining bytes and feed only incremental delta into the same builder.
    {
        let mut f = OpenOptions::new().append(true).open(&session_file).unwrap();
        f.write_all(&full_bytes[split_at..]).unwrap();
    }
    let streams2 = discover_streams(Some(dir.path()), Some("claude-code"), None).unwrap();
    let batch2 = read_deltas(&streams2, &watermarks).unwrap();
    assert!(!batch2.lines.is_empty());
    for line in &batch2.lines {
        assert_eq!(line.generation, 1);
        builder.push_parsed_line(normalizer.parse_line(&line.line).unwrap());
    }
    for wm in batch2.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    let expected_json =
        fs::read_to_string(core_testdata("claude_code/expected_trajectory.json")).unwrap();
    let expected: AtifTrajectory = serde_json::from_str(&expected_json).unwrap();
    assert_eq!(builder.build_trajectory(), expected);

    // Pass 3: rewrite file from scratch -> generation bumps to 2, signaling a clean rebuild.
    let rewritten =
        "{\"type\":\"user\",\"timestamp\":\"2026-12-26T00:00:00Z\",\"message\":{\"role\":\"user\",\"content\":\"fresh start\"}}\n";
    fs::write(&session_file, rewritten).unwrap();

    let streams3 = discover_streams(Some(dir.path()), Some("claude-code"), None).unwrap();
    let batch3 = read_deltas(&streams3, &watermarks).unwrap();
    assert_eq!(batch3.lines.len(), 1);
    assert_eq!(batch3.lines[0].generation, 2);

    let mut rebuilt = TrajectoryBuilder::new("claude-code", "claude_real");
    rebuilt.push_parsed_line(normalizer.parse_line(&batch3.lines[0].line).unwrap());
    let traj = rebuilt.build_trajectory();
    traj.validate().unwrap();
    assert_eq!(traj.steps.len(), 1);
    assert_eq!(traj.steps[0].message, "fresh start");
}
