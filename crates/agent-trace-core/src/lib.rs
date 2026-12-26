//! Core ATIF-v1.8 data model and coding-agent trace normalization primitives.

pub mod atif;
pub mod error;
pub mod normalizer;
pub mod session;

pub use atif::{
    serialize_observation_json, serialize_tool_calls_json, AtifAgent, AtifFinalMetrics,
    AtifMetrics, AtifObservation, AtifObservationResult, AtifSource, AtifStep, AtifToolCall,
    AtifTrajectory, ATIF_SCHEMA_VERSION,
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
