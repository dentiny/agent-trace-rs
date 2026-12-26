#![cfg(feature = "codex")]

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use agent_trace_core::{
    create_normalizer, AtifSource, AtifTrajectory, CodexNormalizer, TraceNormalizer, CODEX_HARNESS,
};

fn fixture_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(rel)
}

#[test]
fn codex_rollout_fixture_matches_expected_atif_trajectory() {
    let file = File::open(fixture_path("codex/rollout.jsonl")).unwrap();
    let session = CodexNormalizer
        .parse_reader("codex_real", BufReader::new(file))
        .unwrap();

    session.trajectory.validate().unwrap();
    assert_eq!(session.skipped_malformed_lines, 1);

    let expected_json =
        std::fs::read_to_string(fixture_path("codex/expected_trajectory.json")).unwrap();
    let expected: AtifTrajectory = serde_json::from_str(&expected_json).unwrap();
    assert_eq!(session.trajectory, expected);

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
    let file = File::open(fixture_path("codex/simple.jsonl")).unwrap();
    let normalizer = create_normalizer(CODEX_HARNESS);
    let session = agent_trace_core::normalizer::parse_reader_with(
        normalizer.as_ref(),
        "s1",
        BufReader::new(file),
    )
    .unwrap();

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 2);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
    assert_eq!(session.trajectory.steps[1].source, AtifSource::Agent);
}
