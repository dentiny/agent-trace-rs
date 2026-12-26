mod common;

use agent_trace_core::{AntigravityNormalizer, AtifSource, ANTIGRAVITY_HARNESS};

#[test]
fn antigravity_transcript_fixture_matches_expected_atif_trajectory() {
    let session = common::assert_fixture_matches_expected(
        &AntigravityNormalizer,
        "ag_real",
        "antigravity/transcript.jsonl",
        "antigravity/expected_trajectory.json",
        0,
    );

    assert_eq!(session.metadata.model_name.as_deref(), Some("gemini-3"));
    assert_eq!(
        session.metadata.first_event_ts.as_deref(),
        Some("2026-12-25T12:00:00Z")
    );
    assert_eq!(
        session.metadata.last_event_ts.as_deref(),
        Some("2026-12-25T12:00:03Z")
    );
}

#[test]
fn antigravity_simple_fixture_falls_back_to_generic_jsonl() {
    let session = common::parse_fixture_by_harness(
        ANTIGRAVITY_HARNESS,
        "sess-ag-1",
        "antigravity/simple.jsonl",
    );

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 3);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::Agent);
    assert_eq!(session.trajectory.steps[1].message, "hello world");
    assert!(session.trajectory.steps[2].message.is_empty());
}
