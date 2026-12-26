mod common;

use agent_trace_core::{AtifSource, CursorNormalizer, CURSOR_HARNESS};

#[test]
fn cursor_transcript_fixture_matches_expected_atif_trajectory() {
    let session = common::assert_fixture_matches_expected(
        &CursorNormalizer,
        "sess-cursor-real",
        "cursor/transcript.jsonl",
        "cursor/expected_trajectory.json",
        0,
    );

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
    let session =
        common::parse_fixture_by_harness(CURSOR_HARNESS, "sess-cursor-1", "cursor/simple.jsonl");

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 1);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
    assert_eq!(session.trajectory.steps[0].message, "hello");
}
