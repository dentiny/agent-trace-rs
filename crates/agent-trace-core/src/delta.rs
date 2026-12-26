//! Provenance-aware delta lines, normalized steps, and session metadata aggregation.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::atif::{
    AtifMetrics, AtifObservation, AtifObservationResult, AtifSource, AtifStep, AtifToolCall,
};

/// Composite key identifying a session (`(harness, session_id)`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SessionKey {
    /// Harness identifier (e.g. `claude-code`, `codex`, `cursor`, `antigravity`).
    pub harness: String,
    /// Session identifier within that harness.
    pub session_id: String,
}

impl SessionKey {
    /// Construct a new session key.
    pub fn new(harness: impl Into<String>, session_id: impl Into<String>) -> Self {
        Self {
            harness: harness.into(),
            session_id: session_id.into(),
        }
    }
}

/// Raw JSONL line produced by an incremental watermark delta reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceDeltaLine {
    /// Stable stream key (typically canonical file or chunk directory path).
    pub file_key: String,
    /// Harness identifier.
    pub harness: String,
    /// Session identifier extracted from the stream path.
    pub session_id: String,
    /// Monotonic rewrite generation (`>= 1`).
    pub generation: i64,
    /// Byte offset of this line within the stream.
    pub line_offset: i64,
    /// Byte length of this line including its trailing newline.
    pub line_bytes: i64,
    /// Raw JSONL payload (without trailing `\r`/`\n`).
    pub line: String,
}

/// Incremental metadata discovered while normalizing a session's trace lines.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionMetadataUpdate {
    /// Harness identifier.
    pub harness: String,
    /// Session identifier.
    pub session_id: String,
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
    /// Earliest observed ISO-8601/RFC-3339 event timestamp.
    pub first_event_ts: Option<String>,
    /// Latest observed ISO-8601/RFC-3339 event timestamp.
    pub last_event_ts: Option<String>,
}

impl SessionMetadataUpdate {
    /// Merge non-empty fields from `other` into `self`.
    ///
    /// Scalar metadata fields adopt the latest non-empty value, while `first_event_ts`
    /// keeps the minimum timestamp and `last_event_ts` keeps the maximum timestamp.
    pub fn merge_from(&mut self, other: &Self) {
        if self.harness.is_empty() && !other.harness.is_empty() {
            self.harness.clone_from(&other.harness);
        }
        if self.session_id.is_empty() && !other.session_id.is_empty() {
            self.session_id.clone_from(&other.session_id);
        }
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
            let should_update = self
                .first_event_ts
                .as_deref()
                .filter(|existing| !existing.is_empty())
                .is_none_or(|existing| ts < existing);
            if should_update {
                self.first_event_ts = Some(ts.to_owned());
            }
        }
        if let Some(ts) = non_empty(other.last_event_ts.as_deref()) {
            let should_update = self
                .last_event_ts
                .as_deref()
                .filter(|existing| !existing.is_empty())
                .is_none_or(|existing| ts > existing);
            if should_update {
                self.last_event_ts = Some(ts.to_owned());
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

/// A normalized ATIF-v1.8 step paired with its source-stream provenance.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedTraceStep {
    /// Stream key from the originating [`TraceDeltaLine`].
    pub file_key: String,
    /// Harness identifier.
    pub harness: String,
    /// Session identifier.
    pub session_id: String,
    /// Rewrite generation from the originating watermark (`>= 1`).
    pub generation: i64,
    /// Byte offset of the source JSONL line.
    pub line_offset: i64,

    /// Event timestamp, if present in the source record.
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

impl Default for NormalizedTraceStep {
    fn default() -> Self {
        Self {
            file_key: String::new(),
            harness: String::new(),
            session_id: String::new(),
            generation: 1,
            line_offset: 0,
            timestamp: None,
            source: AtifSource::Agent,
            model_name: None,
            message: String::new(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            observations: Vec::new(),
            metrics: AtifMetrics::default(),
            extra: None,
        }
    }
}

impl NormalizedTraceStep {
    /// Initialize a step with provenance copied from `delta`.
    pub fn from_delta(delta: &TraceDeltaLine) -> Self {
        Self {
            file_key: delta.file_key.clone(),
            harness: delta.harness.clone(),
            session_id: delta.session_id.clone(),
            generation: delta.generation,
            line_offset: delta.line_offset,
            ..Self::default()
        }
    }

    /// Convert this step into an ATIF-v1.8 wire [`AtifStep`] with the given 1-based `step_id`.
    pub fn to_atif_step(&self, step_id: i64) -> AtifStep {
        let observation = if self.observations.is_empty() {
            None
        } else {
            Some(AtifObservation {
                results: self.observations.clone(),
            })
        };

        let metrics = if self.metrics.is_empty() {
            None
        } else {
            Some(self.metrics.clone())
        };

        AtifStep {
            step_id,
            timestamp: self.timestamp.clone().filter(|s| !s.is_empty()),
            source: self.source,
            model_name: self.model_name.clone().filter(|s| !s.is_empty()),
            message: self.message.clone(),
            reasoning_content: self.reasoning_content.clone().filter(|s| !s.is_empty()),
            tool_calls: self.tool_calls.clone(),
            observation,
            metrics,
            extra: self.extra.clone().filter(|m| !m.is_empty()),
        }
    }
}

/// Output batch returned from normalizing one or more [`TraceDeltaLine`]s.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct NormalizedTraceBatch {
    /// Normalized ATIF steps in input order.
    pub steps: Vec<NormalizedTraceStep>,
    /// Merged session metadata updates keyed deterministically by `(harness, session_id)`.
    pub session_metadata: BTreeMap<SessionKey, SessionMetadataUpdate>,
    /// Count of lines skipped because they were not valid JSON objects.
    pub skipped_malformed_lines: u64,
}

impl NormalizedTraceBatch {
    /// Merge a [`SessionMetadataUpdate`] into the batch's per-session map.
    pub fn record_session_metadata(&mut self, update: &SessionMetadataUpdate) {
        let key = SessionKey::new(update.harness.clone(), update.session_id.clone());
        self.session_metadata
            .entry(key)
            .or_default()
            .merge_from(update);
    }

    /// Compute 1-based per-session monotonic `step_id`s aligned with `self.steps`.
    pub fn assign_step_ids(&self) -> Vec<i64> {
        let mut per_session_seq: HashMap<(&str, &str), i64> = HashMap::new();
        let mut ids = Vec::with_capacity(self.steps.len());
        for step in &self.steps {
            let seq = per_session_seq
                .entry((step.harness.as_str(), step.session_id.as_str()))
                .or_insert(0);
            *seq += 1;
            ids.push(*seq);
        }
        ids
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn session_metadata_merge_preserves_earliest_and_latest_timestamps() {
        let mut meta = SessionMetadataUpdate {
            harness: "codex".to_owned(),
            session_id: "sess-1".to_owned(),
            workspace_uri: Some("/repo".to_owned()),
            first_event_ts: Some("2026-12-25T10:00:05Z".to_owned()),
            last_event_ts: Some("2026-12-25T10:00:05Z".to_owned()),
            ..SessionMetadataUpdate::default()
        };

        let earlier = SessionMetadataUpdate {
            harness: "codex".to_owned(),
            session_id: "sess-1".to_owned(),
            git_branch: Some("main".to_owned()),
            first_event_ts: Some("2026-12-25T10:00:01Z".to_owned()),
            last_event_ts: Some("2026-12-25T10:00:01Z".to_owned()),
            ..SessionMetadataUpdate::default()
        };
        meta.merge_from(&earlier);

        let later = SessionMetadataUpdate {
            harness: "codex".to_owned(),
            session_id: "sess-1".to_owned(),
            model_name: Some("gpt-5".to_owned()),
            workspace_uri: Some(String::new()),
            first_event_ts: Some("2026-12-25T10:00:10Z".to_owned()),
            last_event_ts: Some("2026-12-25T10:00:10Z".to_owned()),
            ..SessionMetadataUpdate::default()
        };
        meta.merge_from(&later);

        assert_eq!(meta.workspace_uri.as_deref(), Some("/repo"));
        assert_eq!(meta.git_branch.as_deref(), Some("main"));
        assert_eq!(meta.model_name.as_deref(), Some("gpt-5"));
        assert_eq!(meta.first_event_ts.as_deref(), Some("2026-12-25T10:00:01Z"));
        assert_eq!(meta.last_event_ts.as_deref(), Some("2026-12-25T10:00:10Z"));
    }

    #[test]
    fn batch_records_metadata_and_assigns_per_session_step_ids() {
        let mut batch = NormalizedTraceBatch::default();
        batch.record_session_metadata(&SessionMetadataUpdate {
            harness: "cursor".to_owned(),
            session_id: "a".to_owned(),
            title: Some("first".to_owned()),
            ..SessionMetadataUpdate::default()
        });
        batch.record_session_metadata(&SessionMetadataUpdate {
            harness: "cursor".to_owned(),
            session_id: "a".to_owned(),
            model_name: Some("claude-sonnet-4".to_owned()),
            ..SessionMetadataUpdate::default()
        });

        let key = SessionKey::new("cursor", "a");
        let merged = batch.session_metadata.get(&key).unwrap();
        assert_eq!(merged.title.as_deref(), Some("first"));
        assert_eq!(merged.model_name.as_deref(), Some("claude-sonnet-4"));

        batch.steps.push(NormalizedTraceStep {
            harness: "cursor".to_owned(),
            session_id: "a".to_owned(),
            ..NormalizedTraceStep::default()
        });
        batch.steps.push(NormalizedTraceStep {
            harness: "codex".to_owned(),
            session_id: "b".to_owned(),
            ..NormalizedTraceStep::default()
        });
        batch.steps.push(NormalizedTraceStep {
            harness: "cursor".to_owned(),
            session_id: "a".to_owned(),
            ..NormalizedTraceStep::default()
        });

        assert_eq!(batch.assign_step_ids(), vec![1, 1, 2]);
    }

    #[test]
    fn step_from_delta_copies_provenance() {
        let delta = TraceDeltaLine {
            file_key: "/tmp/s.jsonl".to_owned(),
            harness: "codex".to_owned(),
            session_id: "s1".to_owned(),
            generation: 2,
            line_offset: 128,
            line_bytes: 42,
            line: r#"{"role":"user"}"#.to_owned(),
        };
        let step = NormalizedTraceStep::from_delta(&delta);
        assert_eq!(step.file_key, "/tmp/s.jsonl");
        assert_eq!(step.harness, "codex");
        assert_eq!(step.session_id, "s1");
        assert_eq!(step.generation, 2);
        assert_eq!(step.line_offset, 128);
    }
}
