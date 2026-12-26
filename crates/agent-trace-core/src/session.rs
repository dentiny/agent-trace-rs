//! Harness-agnostic normalized steps, session metadata, and trajectory assembly.

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::atif::{
    AtifAgent, AtifMetrics, AtifObservation, AtifObservationResult, AtifSource, AtifStep,
    AtifToolCall, AtifTrajectory,
};
use crate::error::Result;

/// A normalized ATIF-v1.8 step prior to `step_id` assignment.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedStep {
    /// Event timestamp (ISO-8601 / RFC-3339), if present in the source record.
    pub timestamp: Option<String>,
    /// ATIF-v1.8 speaker / origin.
    pub source: AtifSource,
    /// Model identifier, if present.
    pub model_name: Option<String>,
    /// Primary message text.
    pub message: String,
    /// Optional thinking / reasoning text.
    pub reasoning_content: Option<String>,
    /// Tool invocations emitted during this step.
    pub tool_calls: Vec<AtifToolCall>,
    /// Tool outputs observed during this step.
    pub observations: Vec<AtifObservationResult>,
    /// Token and cost usage reported for this step.
    pub metrics: AtifMetrics,
    /// Optional harness-specific extension object.
    pub extra: Option<Map<String, Value>>,
}

impl NormalizedStep {
    /// Consume this step and convert it into an ATIF-v1.8 wire [`AtifStep`] without cloning.
    pub fn into_atif_step(self, step_id: i64) -> AtifStep {
        let observation = (!self.observations.is_empty()).then_some(AtifObservation {
            results: self.observations,
        });
        let metrics = (!self.metrics.is_empty()).then_some(self.metrics);

        AtifStep {
            step_id,
            timestamp: self.timestamp.filter(|s| !s.is_empty()),
            source: self.source,
            model_name: self.model_name.filter(|s| !s.is_empty()),
            message: self.message,
            reasoning_content: self.reasoning_content.filter(|s| !s.is_empty()),
            tool_calls: self.tool_calls,
            observation,
            metrics,
            extra: self.extra.filter(|m| !m.is_empty()),
        }
    }

    /// Convert this step into an ATIF-v1.8 wire [`AtifStep`] with the given 1-based `step_id`.
    pub fn to_atif_step(&self, step_id: i64) -> AtifStep {
        self.clone().into_atif_step(step_id)
    }

    /// Serialize this normalized step into a compact ATIF-v1.8 step JSON object.
    ///
    /// # Errors
    ///
    /// Returns [`crate::TraceError::Json`] if `serde_json` serialization fails.
    pub fn to_atif_step_json(&self, step_id: i64) -> Result<String> {
        self.to_atif_step(step_id).to_json()
    }
}

/// Session-level metadata extracted while parsing a coding-agent trace.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMetadata {
    /// In-band session identifier reported by the trace payload, if any.
    pub session_id: Option<String>,
    /// Workspace path or URI (e.g. `cwd`).
    pub workspace_uri: Option<String>,
    /// Git remote repository URL, if known.
    pub git_repo: Option<String>,
    /// Active git branch, if known.
    pub git_branch: Option<String>,
    /// Human-readable session title or summary.
    pub title: Option<String>,
    /// Parent session identifier for subagents / sidechains.
    pub parent_session_id: Option<String>,
    /// Model provider identifier (e.g. `openai`, `anthropic`, `google`).
    pub model_provider: Option<String>,
    /// Model name (e.g. `claude-sonnet-4`, `gpt-5`).
    pub model_name: Option<String>,
    /// Earliest observed ISO-8601 / RFC-3339 event timestamp.
    pub first_event_ts: Option<String>,
    /// Latest observed ISO-8601 / RFC-3339 event timestamp.
    pub last_event_ts: Option<String>,
}

impl SessionMetadata {
    /// Returns `true` when every metadata field is `None` or empty.
    pub fn is_empty(&self) -> bool {
        non_empty(self.session_id.as_deref()).is_none()
            && non_empty(self.workspace_uri.as_deref()).is_none()
            && non_empty(self.git_repo.as_deref()).is_none()
            && non_empty(self.git_branch.as_deref()).is_none()
            && non_empty(self.title.as_deref()).is_none()
            && non_empty(self.parent_session_id.as_deref()).is_none()
            && non_empty(self.model_provider.as_deref()).is_none()
            && non_empty(self.model_name.as_deref()).is_none()
            && non_empty(self.first_event_ts.as_deref()).is_none()
            && non_empty(self.last_event_ts.as_deref()).is_none()
    }

    /// Merge non-empty fields from `other` into `self`.
    ///
    /// Scalar fields adopt the latest non-empty value, while `first_event_ts` keeps the
    /// earliest timestamp and `last_event_ts` keeps the latest timestamp.
    pub fn merge_from(&mut self, other: &Self) {
        overwrite_if_non_empty(&mut self.session_id, other.session_id.as_deref());
        overwrite_if_non_empty(&mut self.workspace_uri, other.workspace_uri.as_deref());
        overwrite_if_non_empty(&mut self.git_repo, other.git_repo.as_deref());
        overwrite_if_non_empty(&mut self.git_branch, other.git_branch.as_deref());
        overwrite_if_non_empty(&mut self.title, other.title.as_deref());
        overwrite_if_non_empty(
            &mut self.parent_session_id,
            other.parent_session_id.as_deref(),
        );
        overwrite_if_non_empty(&mut self.model_provider, other.model_provider.as_deref());
        overwrite_if_non_empty(&mut self.model_name, other.model_name.as_deref());

        if let Some(ts) = non_empty(other.first_event_ts.as_deref()) {
            let should_update =
                non_empty(self.first_event_ts.as_deref()).is_none_or(|existing| ts < existing);
            if should_update {
                self.first_event_ts = Some(ts.to_owned());
            }
        }
        if let Some(ts) = non_empty(other.last_event_ts.as_deref()) {
            let should_update =
                non_empty(self.last_event_ts.as_deref()).is_none_or(|existing| ts > existing);
            if should_update {
                self.last_event_ts = Some(ts.to_owned());
            }
        }
    }

    /// Move non-empty fields from an owned `other` into `self` without extra string allocations.
    pub(crate) fn merge_from_owned(&mut self, other: Self) {
        move_if_non_empty(&mut self.session_id, other.session_id);
        move_if_non_empty(&mut self.workspace_uri, other.workspace_uri);
        move_if_non_empty(&mut self.git_repo, other.git_repo);
        move_if_non_empty(&mut self.git_branch, other.git_branch);
        move_if_non_empty(&mut self.title, other.title);
        move_if_non_empty(&mut self.parent_session_id, other.parent_session_id);
        move_if_non_empty(&mut self.model_provider, other.model_provider);
        move_if_non_empty(&mut self.model_name, other.model_name);

        if let Some(ts) = other.first_event_ts.filter(|s| !s.is_empty()) {
            if non_empty(self.first_event_ts.as_deref())
                .is_none_or(|existing| ts.as_str() < existing)
            {
                self.first_event_ts = Some(ts);
            }
        }
        if let Some(ts) = other.last_event_ts.filter(|s| !s.is_empty()) {
            if non_empty(self.last_event_ts.as_deref())
                .is_none_or(|existing| ts.as_str() > existing)
            {
                self.last_event_ts = Some(ts);
            }
        }
    }
}

fn non_empty(s: Option<&str>) -> Option<&str> {
    s.filter(|v| !v.is_empty())
}

fn overwrite_if_non_empty(target: &mut Option<String>, incoming: Option<&str>) {
    if let Some(val) = non_empty(incoming) {
        *target = Some(val.to_owned());
    }
}

fn move_if_non_empty(target: &mut Option<String>, incoming: Option<String>) {
    if let Some(val) = incoming.filter(|s| !s.is_empty()) {
        *target = Some(val);
    }
}

/// Result of parsing a single JSONL trace line.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct ParsedLine {
    /// Zero, one, or more normalized steps produced from the line.
    pub steps: Vec<NormalizedStep>,
    /// Optional session metadata extracted from the line.
    pub metadata: Option<SessionMetadata>,
}

impl ParsedLine {
    /// Returns `true` when the line produced neither steps nor metadata.
    pub fn is_empty(&self) -> bool {
        self.steps.is_empty() && self.metadata.as_ref().is_none_or(SessionMetadata::is_empty)
    }
}

/// Complete output from assembling a normalized session or segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedSession {
    /// Assembled ATIF-v1.8 trajectory document.
    pub trajectory: AtifTrajectory,
    /// Merged session metadata discovered across all parsed lines.
    pub metadata: SessionMetadata,
    /// Count of lines skipped because they were not valid JSON objects.
    pub skipped_malformed_lines: u64,
}

/// Incrementally accumulates [`ParsedLine`]s into an [`AtifTrajectory`] and [`SessionMetadata`].
#[derive(Debug, Clone)]
pub struct TrajectoryBuilder {
    harness: String,
    session_id: String,
    first_step_id: i64,
    steps: Vec<NormalizedStep>,
    metadata: SessionMetadata,
    skipped_malformed_lines: u64,
}

impl TrajectoryBuilder {
    /// Create a builder for the given harness and session identifier (starting at `step_id = 1`).
    pub fn new(harness: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            harness: harness.into(),
            session_id: session_id.into(),
            first_step_id: 1,
            steps: Vec::new(),
            metadata: SessionMetadata::default(),
            skipped_malformed_lines: 0,
        }
    }

    /// Override the starting 1-based `step_id` (useful when serializing a trajectory segment).
    #[must_use]
    pub const fn with_first_step_id(mut self, first_step_id: i64) -> Self {
        self.first_step_id = first_step_id;
        self
    }

    /// Append a parsed line's steps and merge its metadata, if any.
    pub fn push_parsed_line(&mut self, parsed: ParsedLine) {
        self.steps.extend(parsed.steps);
        if let Some(meta) = parsed.metadata {
            self.metadata.merge_from_owned(meta);
        }
    }

    /// Append a single normalized step.
    pub fn push_step(&mut self, step: NormalizedStep) {
        self.steps.push(step);
    }

    /// Merge a [`SessionMetadata`] update into the accumulated session metadata.
    pub fn merge_metadata(&mut self, meta: &SessionMetadata) {
        self.metadata.merge_from(meta);
    }

    /// Increment the counter of skipped malformed lines.
    pub fn record_malformed_line(&mut self) {
        self.skipped_malformed_lines += 1;
    }

    /// Borrow the accumulated normalized steps.
    pub fn steps(&self) -> &[NormalizedStep] {
        &self.steps
    }

    /// Borrow the merged session metadata.
    pub const fn metadata(&self) -> &SessionMetadata {
        &self.metadata
    }

    /// Return the count of skipped malformed lines.
    pub const fn skipped_malformed_lines(&self) -> u64 {
        self.skipped_malformed_lines
    }

    /// Build an [`AtifTrajectory`] snapshot without consuming the builder.
    pub fn build_trajectory(&self) -> AtifTrajectory {
        let resolved_session_id = if self.session_id.is_empty() {
            self.metadata.session_id.as_deref().unwrap_or("")
        } else {
            self.session_id.as_str()
        };
        let agent = AtifAgent {
            name: self.harness.clone(),
            model_name: self.metadata.model_name.clone().filter(|m| !m.is_empty()),
        };
        let atif_steps = self
            .steps
            .iter()
            .enumerate()
            .map(|(offset, step)| {
                let step_id = self.first_step_id + i64::try_from(offset).unwrap_or(i64::MAX);
                step.to_atif_step(step_id)
            })
            .collect();
        AtifTrajectory::new(agent, resolved_session_id, atif_steps)
    }

    /// Consume the builder and return a [`NormalizedSession`] without cloning accumulated steps.
    pub fn finish(self) -> NormalizedSession {
        let resolved_session_id = if self.session_id.is_empty() {
            self.metadata.session_id.clone().unwrap_or_default()
        } else {
            self.session_id
        };
        let agent = AtifAgent {
            name: self.harness,
            model_name: self.metadata.model_name.clone().filter(|m| !m.is_empty()),
        };
        let first_step_id = self.first_step_id;
        let atif_steps = self
            .steps
            .into_iter()
            .enumerate()
            .map(|(offset, step)| {
                let step_id = first_step_id + i64::try_from(offset).unwrap_or(i64::MAX);
                step.into_atif_step(step_id)
            })
            .collect();
        let trajectory = AtifTrajectory::new(agent, resolved_session_id, atif_steps);
        NormalizedSession {
            trajectory,
            metadata: self.metadata,
            skipped_malformed_lines: self.skipped_malformed_lines,
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn normalized_step_converts_and_serializes_to_atif_json() {
        let step = NormalizedStep {
            timestamp: Some(String::new()),
            source: AtifSource::Agent,
            model_name: Some("gemini-3".to_owned()),
            message: "answer".to_owned(),
            reasoning_content: Some("think".to_owned()),
            tool_calls: vec![AtifToolCall::from_arguments_value(
                "fc_1",
                "grep",
                Some(json!({"q": "foo"})),
            )],
            observations: Vec::new(),
            metrics: AtifMetrics {
                input_tokens: Some(50),
                cached_tokens: None,
                output_tokens: Some(12),
                cost_usd: None,
            },
            extra: Some(Map::new()),
        };

        let json_str = step.to_atif_step_json(1).unwrap();
        assert_eq!(
            json_str,
            r#"{"step_id":1,"source":"agent","model_name":"gemini-3","message":"answer","reasoning_content":"think","tool_calls":[{"tool_call_id":"fc_1","function_name":"grep","arguments":{"q":"foo"}}],"metrics":{"prompt_tokens":50,"completion_tokens":12}}"#
        );
    }

    #[test]
    fn session_metadata_merge_preserves_earliest_and_latest_timestamps() {
        let mut meta = SessionMetadata {
            workspace_uri: Some("/repo".to_owned()),
            first_event_ts: Some("2026-12-25T10:00:05Z".to_owned()),
            last_event_ts: Some("2026-12-25T10:00:05Z".to_owned()),
            ..SessionMetadata::default()
        };

        let earlier = SessionMetadata {
            git_branch: Some("main".to_owned()),
            first_event_ts: Some("2026-12-25T10:00:01Z".to_owned()),
            last_event_ts: Some("2026-12-25T10:00:01Z".to_owned()),
            ..SessionMetadata::default()
        };
        meta.merge_from(&earlier);

        let later = SessionMetadata {
            model_name: Some("gpt-5".to_owned()),
            workspace_uri: Some(String::new()),
            first_event_ts: Some("2026-12-25T10:00:10Z".to_owned()),
            last_event_ts: Some("2026-12-25T10:00:10Z".to_owned()),
            ..SessionMetadata::default()
        };
        meta.merge_from(&later);

        assert!(!meta.is_empty());
        assert_eq!(meta.workspace_uri.as_deref(), Some("/repo"));
        assert_eq!(meta.git_branch.as_deref(), Some("main"));
        assert_eq!(meta.model_name.as_deref(), Some("gpt-5"));
        assert_eq!(meta.first_event_ts.as_deref(), Some("2026-12-25T10:00:01Z"));
        assert_eq!(meta.last_event_ts.as_deref(), Some("2026-12-25T10:00:10Z"));
    }

    #[test]
    fn parsed_line_is_empty_treats_blank_metadata_as_empty() {
        let line = ParsedLine {
            steps: Vec::new(),
            metadata: Some(SessionMetadata {
                title: Some(String::new()),
                ..SessionMetadata::default()
            }),
        };
        assert!(line.is_empty());
    }

    #[test]
    fn trajectory_builder_assembles_segment_and_tracks_malformed_lines() {
        let mut builder = TrajectoryBuilder::new("codex", "sess-1").with_first_step_id(10);
        builder.push_parsed_line(ParsedLine {
            steps: Vec::new(),
            metadata: Some(SessionMetadata {
                workspace_uri: Some("/repo".to_owned()),
                model_name: Some("gpt-5".to_owned()),
                ..SessionMetadata::default()
            }),
        });
        builder.push_parsed_line(ParsedLine {
            steps: vec![
                NormalizedStep {
                    source: AtifSource::User,
                    message: "fix bug".to_owned(),
                    ..NormalizedStep::default()
                },
                NormalizedStep {
                    source: AtifSource::Agent,
                    message: "done".to_owned(),
                    metrics: AtifMetrics {
                        input_tokens: Some(30),
                        output_tokens: Some(10),
                        ..AtifMetrics::default()
                    },
                    ..NormalizedStep::default()
                },
            ],
            metadata: None,
        });
        builder.record_malformed_line();

        let session = builder.finish();
        session.trajectory.validate().unwrap();
        assert_eq!(session.skipped_malformed_lines, 1);
        assert_eq!(session.metadata.workspace_uri.as_deref(), Some("/repo"));
        assert_eq!(session.trajectory.agent.name, "codex");
        assert_eq!(
            session.trajectory.agent.model_name.as_deref(),
            Some("gpt-5")
        );
        assert_eq!(session.trajectory.steps.len(), 2);
        assert_eq!(session.trajectory.steps[0].step_id, 10);
        assert_eq!(session.trajectory.steps[1].step_id, 11);
        assert_eq!(
            session
                .trajectory
                .final_metrics
                .as_ref()
                .unwrap()
                .total_prompt_tokens,
            Some(30)
        );
    }

    #[test]
    fn trajectory_builder_falls_back_to_in_band_session_id() {
        let mut builder = TrajectoryBuilder::new("claude-code", "");
        builder.merge_metadata(&SessionMetadata {
            session_id: Some("in-band-42".to_owned()),
            ..SessionMetadata::default()
        });
        let traj = builder.build_trajectory();
        assert_eq!(traj.session_id, "in-band-42");
        traj.validate().unwrap();
    }
}
