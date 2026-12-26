//! Core ATIF-v1.8 data model and coding-agent trace normalization primitives.
//!
//! # Quick Start
//!
//! ```rust
//! use agent_trace_core::{create_normalizer, normalizer::parse_lines_with, AtifSource};
//!
//! let normalizer = create_normalizer("generic");
//! let lines = [
//!     r#"{"role":"user","content":"Hello","timestamp":"2026-12-25T10:00:00Z"}"#,
//!     r#"{"role":"assistant","content":"Hi there!","model":"demo-1"}"#,
//! ];
//!
//! let session = parse_lines_with(normalizer.as_ref(), "sess-1", lines);
//! session.trajectory.validate().unwrap();
//! assert_eq!(session.trajectory.steps.len(), 2);
//! assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
//! assert_eq!(session.trajectory.steps[1].source, AtifSource::Agent);
//! ```

pub mod atif;
pub mod error;
pub mod normalizer;
pub mod session;

pub use atif::{
    get_role, serialize_observation_json, serialize_tool_calls_json, AtifAgent, AtifFinalMetrics,
    AtifMetrics, AtifObservation, AtifObservationResult, AtifSource, AtifStep, AtifToolCall,
    AtifTrajectory, Role, ATIF_SCHEMA_VERSION,
};
pub use error::{Result, TraceError};
pub use normalizer::{create_normalizer, GenericJsonlNormalizer, TraceNormalizer};
#[cfg(feature = "antigravity")]
pub use normalizer::{AntigravityNormalizer, ANTIGRAVITY_HARNESS};
#[cfg(feature = "claude-code")]
pub use normalizer::{ClaudeCodeNormalizer, CLAUDE_CODE_HARNESS};
#[cfg(feature = "codex")]
pub use normalizer::{CodexNormalizer, CODEX_HARNESS};
#[cfg(feature = "cursor")]
pub use normalizer::{CursorNormalizer, CURSOR_HARNESS};
pub use session::{
    NormalizedSession, NormalizedStep, ParsedLine, SessionMetadata, TrajectoryBuilder,
};
