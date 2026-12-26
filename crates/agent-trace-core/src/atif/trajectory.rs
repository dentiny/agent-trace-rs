//! ATIF-v1.8 trajectory document, final metrics aggregation, and validation.

use serde::{Deserialize, Serialize};

use crate::atif::{is_none_or_empty, AtifMetrics, AtifStep, ATIF_SCHEMA_VERSION};
use crate::error::{Result, TraceError};

/// Agent metadata block inside an ATIF-v1.8 trajectory document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AtifAgent {
    /// Harness / agent name (e.g. `claude-code`, `codex`, `cursor`, `antigravity`).
    pub name: String,
    /// Primary model identifier observed during the session.
    #[serde(default, skip_serializing_if = "is_none_or_empty")]
    pub model_name: Option<String>,
}

/// Aggregated metrics across all steps in an ATIF-v1.8 trajectory document.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtifFinalMetrics {
    /// Sum of `prompt_tokens` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_prompt_tokens: Option<i64>,
    /// Sum of `cached_tokens` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cached_tokens: Option<i64>,
    /// Sum of `completion_tokens` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_completion_tokens: Option<i64>,
    /// Sum of `cost_usd` across steps that reported it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_cost_usd: Option<f64>,
    /// Total number of steps in the trajectory or segment.
    pub total_steps: i64,
}

impl AtifFinalMetrics {
    /// Aggregate metrics across `steps`, returning `None` when no step reported any metric.
    pub fn from_steps(steps: &[AtifStep]) -> Option<Self> {
        let mut totals = AtifMetrics::default();
        for step in steps {
            if let Some(metrics) = &step.metrics {
                totals.accumulate(metrics);
            }
        }
        if totals.is_empty() {
            return None;
        }
        Some(Self {
            total_prompt_tokens: totals.input_tokens,
            total_cached_tokens: totals.cached_tokens,
            total_completion_tokens: totals.output_tokens,
            total_cost_usd: totals.cost_usd,
            total_steps: i64::try_from(steps.len()).unwrap_or(i64::MAX),
        })
    }
}

/// Complete ATIF-v1.8 trajectory JSON document for a session or segment.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AtifTrajectory {
    /// Schema identifier (`ATIF-v1.8`).
    pub schema_version: String,
    /// Session identifier within the harness.
    pub session_id: String,
    /// Agent / harness metadata.
    pub agent: AtifAgent,
    /// Ordered ATIF-v1.8 steps.
    pub steps: Vec<AtifStep>,
    /// Aggregated token/cost totals (omitted when no step reported metrics).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub final_metrics: Option<AtifFinalMetrics>,
}

impl AtifTrajectory {
    /// Construct an ATIF-v1.8 trajectory document, automatically aggregating `final_metrics`.
    pub fn new(agent: AtifAgent, session_id: impl Into<String>, steps: Vec<AtifStep>) -> Self {
        let final_metrics = AtifFinalMetrics::from_steps(&steps);
        Self {
            schema_version: ATIF_SCHEMA_VERSION.to_owned(),
            session_id: session_id.into(),
            agent,
            steps,
            final_metrics,
        }
    }

    /// Perform basic structural validation against ATIF-v1.8 invariants.
    ///
    /// # Errors
    ///
    /// Returns [`TraceError::Validation`] if `schema_version` is not [`ATIF_SCHEMA_VERSION`],
    /// `session_id` or `agent.name` is blank, or `step_id` values are not positive and
    /// strictly increasing.
    pub fn validate(&self) -> Result<()> {
        if self.schema_version != ATIF_SCHEMA_VERSION {
            return Err(TraceError::Validation(format!(
                "unsupported schema_version '{}', expected '{ATIF_SCHEMA_VERSION}'",
                self.schema_version
            )));
        }
        if self.session_id.trim().is_empty() {
            return Err(TraceError::Validation(
                "session_id must not be empty".to_owned(),
            ));
        }
        if self.agent.name.trim().is_empty() {
            return Err(TraceError::Validation(
                "agent.name must not be empty".to_owned(),
            ));
        }
        let mut prev_step_id: Option<i64> = None;
        for step in &self.steps {
            if step.step_id < 1 {
                return Err(TraceError::Validation(format!(
                    "step_id {} must be >= 1",
                    step.step_id
                )));
            }
            if let Some(prev) = prev_step_id {
                if step.step_id <= prev {
                    return Err(TraceError::Validation(format!(
                        "step_id {} is not strictly increasing after {prev}",
                        step.step_id
                    )));
                }
            }
            prev_step_id = Some(step.step_id);
        }
        Ok(())
    }

    /// Serialize this trajectory document to a compact ATIF-v1.8 JSON string.
    ///
    /// # Errors
    ///
    /// Returns [`TraceError::Json`] if `serde_json` serialization fails.
    pub fn to_json(&self) -> Result<String> {
        Ok(serde_json::to_string(self)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::atif::AtifSource;

    #[test]
    fn trajectory_aggregates_final_metrics_and_validates() {
        let agent = AtifAgent {
            name: "claude-code".to_owned(),
            model_name: Some("claude-sonnet-4".to_owned()),
        };
        let steps = vec![
            AtifStep {
                step_id: 1,
                timestamp: None,
                source: AtifSource::User,
                model_name: None,
                message: "hi".to_owned(),
                reasoning_content: None,
                tool_calls: Vec::new(),
                observation: None,
                metrics: None,
                extra: None,
            },
            AtifStep {
                step_id: 2,
                timestamp: None,
                source: AtifSource::Agent,
                model_name: Some("claude-sonnet-4".to_owned()),
                message: "hello".to_owned(),
                reasoning_content: None,
                tool_calls: Vec::new(),
                observation: None,
                metrics: Some(AtifMetrics {
                    input_tokens: Some(100),
                    cached_tokens: Some(40),
                    output_tokens: Some(25),
                    cost_usd: Some(0.01),
                }),
                extra: None,
            },
        ];

        let trajectory = AtifTrajectory::new(agent, "sess-1", steps);
        trajectory.validate().unwrap();
        assert_eq!(trajectory.schema_version, ATIF_SCHEMA_VERSION);
        assert_eq!(trajectory.steps.len(), 2);

        let final_metrics = trajectory.final_metrics.as_ref().unwrap();
        assert_eq!(final_metrics.total_prompt_tokens, Some(100));
        assert_eq!(final_metrics.total_cached_tokens, Some(40));
        assert_eq!(final_metrics.total_completion_tokens, Some(25));
        assert_eq!(final_metrics.total_cost_usd, Some(0.01));
        assert_eq!(final_metrics.total_steps, 2);

        let serialized = trajectory.to_json().unwrap();
        let roundtrip: AtifTrajectory = serde_json::from_str(&serialized).unwrap();
        assert_eq!(roundtrip, trajectory);
    }

    #[test]
    fn trajectory_omits_final_metrics_when_no_step_reports_usage() {
        let agent = AtifAgent {
            name: "cursor".to_owned(),
            model_name: None,
        };
        let steps = vec![AtifStep {
            step_id: 1,
            timestamp: None,
            source: AtifSource::User,
            model_name: None,
            message: "ping".to_owned(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            observation: None,
            metrics: None,
            extra: None,
        }];
        let trajectory = AtifTrajectory::new(agent, "s1", steps);
        assert!(trajectory.final_metrics.is_none());
        let json_str = trajectory.to_json().unwrap();
        assert!(!json_str.contains("final_metrics"));
    }

    #[test]
    fn trajectory_validation_rejects_bad_invariants() {
        let mut traj = AtifTrajectory {
            schema_version: "ATIF-v0.1".to_owned(),
            session_id: "s1".to_owned(),
            agent: AtifAgent {
                name: "codex".to_owned(),
                model_name: None,
            },
            steps: Vec::new(),
            final_metrics: None,
        };
        assert!(traj.validate().is_err());

        traj.schema_version = ATIF_SCHEMA_VERSION.to_owned();
        traj.steps.push(AtifStep {
            step_id: 2,
            timestamp: None,
            source: AtifSource::User,
            model_name: None,
            message: "a".to_owned(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            observation: None,
            metrics: None,
            extra: None,
        });
        traj.steps.push(AtifStep {
            step_id: 2,
            timestamp: None,
            source: AtifSource::Agent,
            model_name: None,
            message: "b".to_owned(),
            reasoning_content: None,
            tool_calls: Vec::new(),
            observation: None,
            metrics: None,
            extra: None,
        });
        assert!(traj.validate().is_err());
    }
}
