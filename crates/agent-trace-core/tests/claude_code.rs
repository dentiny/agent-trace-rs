#![cfg(feature = "claude-code")]

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use agent_trace_core::{
    create_normalizer, AtifSource, AtifTrajectory, ClaudeCodeNormalizer, TraceNormalizer,
    CLAUDE_CODE_HARNESS,
};

fn fixture_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(rel)
}

#[test]
fn claude_code_session_fixture_matches_expected_atif_trajectory() {
    let file = File::open(fixture_path("claude_code/session.jsonl")).unwrap();
    let session = ClaudeCodeNormalizer
        .parse_reader("claude_real", BufReader::new(file))
        .unwrap();

    session.trajectory.validate().unwrap();
    assert_eq!(session.skipped_malformed_lines, 0);

    let expected_json =
        std::fs::read_to_string(fixture_path("claude_code/expected_trajectory.json")).unwrap();
    let expected: AtifTrajectory = serde_json::from_str(&expected_json).unwrap();
    assert_eq!(session.trajectory, expected);

    assert_eq!(session.metadata.session_id.as_deref(), Some("sess-cc-1"));
    assert_eq!(session.metadata.title.as_deref(), Some("Refactor parser"));
    assert_eq!(session.metadata.workspace_uri.as_deref(), Some("/repo"));
    assert_eq!(session.metadata.git_branch.as_deref(), Some("feat/core"));
    assert_eq!(
        session.metadata.first_event_ts.as_deref(),
        Some("2026-12-25T11:00:00Z")
    );
    assert_eq!(
        session.metadata.last_event_ts.as_deref(),
        Some("2026-12-25T11:00:03Z")
    );
}

#[test]
fn claude_code_simple_fixture_falls_back_to_generic_jsonl() {
    let file = File::open(fixture_path("claude_code/simple.jsonl")).unwrap();
    let normalizer = create_normalizer(CLAUDE_CODE_HARNESS);
    let session = agent_trace_core::normalizer::parse_reader_with(
        normalizer.as_ref(),
        "s1",
        BufReader::new(file),
    )
    .unwrap();

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 1);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
    assert_eq!(session.trajectory.steps[0].message, "hi");
}
