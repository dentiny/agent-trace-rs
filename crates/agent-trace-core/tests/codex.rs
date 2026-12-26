mod common;

use agent_trace_core::{AtifSource, CodexNormalizer, CODEX_HARNESS};

#[test]
fn codex_rollout_fixture_matches_expected_atif_trajectory() {
    let session = common::assert_fixture_matches_expected(
        &CodexNormalizer,
        "codex_real",
        "codex/rollout.jsonl",
        "codex/expected_trajectory.json",
        1,
    );

    assert_eq!(
        session.metadata.session_id.as_deref(),
        Some("01a295a5-113b-7663-8592-11d9a028de20")
    );
    assert_eq!(session.metadata.workspace_uri.as_deref(), Some("/repo"));
    assert_eq!(
        session.metadata.git_repo.as_deref(),
        Some("https://github.com/dentiny/agent-trace-rs.git")
    );
    assert_eq!(session.metadata.git_branch.as_deref(), Some("main"));
    assert_eq!(session.metadata.model_provider.as_deref(), Some("openai"));
    assert_eq!(session.metadata.model_name.as_deref(), Some("gpt-5"));
    assert_eq!(
        session.metadata.first_event_ts.as_deref(),
        Some("2026-12-25T10:00:00Z")
    );
    assert_eq!(
        session.metadata.last_event_ts.as_deref(),
        Some("2026-12-25T10:00:05Z")
    );
}

#[test]
fn codex_simple_fixture_falls_back_to_generic_jsonl() {
    let session = common::parse_fixture_by_harness(CODEX_HARNESS, "s1", "codex/simple.jsonl");

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 2);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
    assert_eq!(session.trajectory.steps[1].source, AtifSource::Agent);
}
