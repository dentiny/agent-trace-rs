#![cfg(feature = "antigravity")]

use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use agent_trace_core::{
    create_normalizer, AntigravityNormalizer, AtifSource, AtifTrajectory, TraceNormalizer,
    ANTIGRAVITY_HARNESS,
};

fn fixture_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(rel)
}

#[test]
fn antigravity_transcript_fixture_matches_expected_atif_trajectory() {
    let file = File::open(fixture_path("antigravity/transcript.jsonl")).unwrap();
    let session = AntigravityNormalizer
        .parse_reader("ag_real", BufReader::new(file))
        .unwrap();

    session.trajectory.validate().unwrap();
    assert_eq!(session.skipped_malformed_lines, 0);

    let expected_json =
        std::fs::read_to_string(fixture_path("antigravity/expected_trajectory.json")).unwrap();
    let expected: AtifTrajectory = serde_json::from_str(&expected_json).unwrap();
    assert_eq!(session.trajectory, expected);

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
    let file = File::open(fixture_path("antigravity/simple.jsonl")).unwrap();
    let normalizer = create_normalizer(ANTIGRAVITY_HARNESS);
    let session = agent_trace_core::normalizer::parse_reader_with(
        normalizer.as_ref(),
        "sess-ag-1",
        BufReader::new(file),
    )
    .unwrap();

    assert_eq!(session.skipped_malformed_lines, 0);
    assert_eq!(session.trajectory.steps.len(), 3);
    assert_eq!(session.trajectory.steps[0].source, AtifSource::Agent);
    assert_eq!(session.trajectory.steps[1].message, "hello world");
    assert!(session.trajectory.steps[2].message.is_empty());
}
