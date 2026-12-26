use std::fs::File;
use std::io::BufReader;
use std::path::{Path, PathBuf};

use agent_trace_core::{
    create_normalizer, normalizer::parse_reader_with, AtifTrajectory, NormalizedSession,
    TraceNormalizer,
};

pub fn fixture_path(rel: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("testdata")
        .join(rel)
}

pub fn assert_fixture_matches_expected<N: TraceNormalizer>(
    normalizer: &N,
    session_id: &str,
    input_rel: &str,
    expected_rel: &str,
    expected_malformed: u64,
) -> NormalizedSession {
    let file = File::open(fixture_path(input_rel)).unwrap();
    let session = normalizer
        .parse_reader(session_id, BufReader::new(file))
        .unwrap();

    session.trajectory.validate().unwrap();
    assert_eq!(session.skipped_malformed_lines, expected_malformed);

    let expected_json = std::fs::read_to_string(fixture_path(expected_rel)).unwrap();
    let expected: AtifTrajectory = serde_json::from_str(&expected_json).unwrap();
    assert_eq!(session.trajectory, expected);
    session
}

pub fn parse_fixture_by_harness(
    harness: &str,
    session_id: &str,
    input_rel: &str,
) -> NormalizedSession {
    let file = File::open(fixture_path(input_rel)).unwrap();
    let normalizer = create_normalizer(harness);
    parse_reader_with(normalizer.as_ref(), session_id, BufReader::new(file)).unwrap()
}
