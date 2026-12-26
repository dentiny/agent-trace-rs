mod common;

use agent_trace_core::{AtifSource, ClaudeCodeNormalizer, CLAUDE_CODE_HARNESS};

#[test]
fn claude_code_session_fixture_matches_expected_atif_trajectory() {
    let session = common::assert_fixture_matches_expected(
        &ClaudeCodeNormalizer,
        "claude_real",
        "claude_code/session.jsonl",
        "claude_code/expected_trajectory.json",
        0,
    );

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
    let session =
        common::parse_fixture_by_harness(CLAUDE_CODE_HARNESS, "s1", "claude_code/simple.jsonl");

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 1);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
    assert_eq!(session.trajectory.steps[0].message, "hi");
}
