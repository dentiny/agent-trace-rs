//! Core ATIF-v1.8 data model and coding-agent trace normalization primitives.

pub mod atif;
pub mod delta;
pub mod error;

pub use atif::{
    serialize_observation_json, serialize_step_json, serialize_tool_calls_json,
    serialize_trajectory_json, AtifAgent, AtifFinalMetrics, AtifMetrics, AtifObservation,
    AtifObservationResult, AtifSource, AtifStep, AtifToolCall, AtifTrajectory, ATIF_SCHEMA_VERSION,
};
pub use delta::{
    NormalizedTraceBatch, NormalizedTraceStep, SessionKey, SessionMetadataUpdate, TraceDeltaLine,
};
pub use error::{Result, TraceError};
