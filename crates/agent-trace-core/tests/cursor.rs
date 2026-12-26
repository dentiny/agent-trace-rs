#![cfg(feature = "cursor")]

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use agent_trace_core::{
    create_normalizer, AtifSource, AtifTrajectory, CursorNormalizer, TraceNormalizer,
    CURSOR_HARNESS,
};

fn fixture_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(rel)
}

#[test]
fn cursor_transcript_fixture_matches_expected_atif_trajectory() {
    let file = File::open(fixture_path("cursor/transcript.jsonl")).unwrap();
    let session = CursorNormalizer
        .parse_reader("sess-cursor-real", BufReader::new(file))
        .unwrap();

    session.trajectory.validate().unwrap();
    assert_eq!(session.skipped_malformed_lines, 0);

    let expected_json =
        std::fs::read_to_string(fixture_path("cursor/expected_trajectory.json")).unwrap();
    let expected: AtifTrajectory = serde_json::from_str(&expected_json).unwrap();
    assert_eq!(session.trajectory, expected);

    assert_eq!(session.metadata.workspace_uri.as_deref(), Some("/repo"));
    assert_eq!(session.metadata.git_branch.as_deref(), Some("main"));
    assert_eq!(
        session.metadata.model_name.as_deref(),
        Some("claude-opus-4")
    );
    assert_eq!(
        session.metadata.first_event_ts.as_deref(),
        Some("2026-12-25T13:00:00Z")
    );
    assert_eq!(
        session.metadata.last_event_ts.as_deref(),
        Some("2026-12-25T13:00:03Z")
    );
}

#[test]
fn cursor_simple_fixture_falls_back_to_generic_jsonl() {
    let file = File::open(fixture_path("cursor/simple.jsonl")).unwrap();
    let normalizer = create_normalizer(CURSOR_HARNESS);
    let session = agent_trace_core::normalizer::parse_reader_with(
        normalizer.as_ref(),
        "sess-cursor-1",
        BufReader::new(file),
    )
    .unwrap();

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 1);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
    assert_eq!(session.trajectory.steps[0].message, "hello");
}
