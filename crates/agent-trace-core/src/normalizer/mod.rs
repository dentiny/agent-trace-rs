//! Pluggable multi-harness JSONL-to-ATIF-v1.8 normalizers.

#[cfg(feature = "antigravity")]
pub mod antigravity;
#[cfg(feature = "claude-code")]
pub mod claude_code;
#[cfg(feature = "codex")]
pub mod codex;
#[cfg(feature = "cursor")]
pub mod cursor;
pub mod generic;
pub(crate) mod json_helpers;

use std::io::BufRead;

#[cfg(feature = "antigravity")]
pub use antigravity::{AntigravityNormalizer, ANTIGRAVITY_HARNESS};
#[cfg(feature = "claude-code")]
pub use claude_code::{ClaudeCodeNormalizer, CLAUDE_CODE_HARNESS};
#[cfg(feature = "codex")]
pub use codex::{CodexNormalizer, CODEX_HARNESS};
#[cfg(feature = "cursor")]
pub use cursor::{CursorNormalizer, CURSOR_HARNESS};
pub use generic::GenericJsonlNormalizer;

use crate::error::Result;
use crate::session::{NormalizedSession, ParsedLine, TrajectoryBuilder};

/// Normalizes raw JSONL records from a specific coding-agent harness into ATIF-v1.8 steps
/// and [`crate::SessionMetadata`].
pub trait TraceNormalizer: Send + Sync {
    /// Stable harness identifier (e.g. `"claude-code"`, `"codex"`, `"cursor"`, `"antigravity"`).
    fn name(&self) -> &str;

    /// Parse and normalize a single non-empty JSONL line.
    ///
    /// Valid lines that carry no ATIF step or metadata (such as progress/heartbeat events)
    /// should return `Ok(ParsedLine::default())`. Non-JSON or non-object lines should return
    /// an error so streaming callers can count them as malformed.
    ///
    /// # Errors
    ///
    /// Returns [`crate::TraceError::Json`] or [`crate::TraceError::MalformedLine`] if `line`
    /// is not a valid JSON object record.
    fn parse_line(&self, line: &str) -> Result<ParsedLine>;

    /// Normalize an iterator of JSONL lines into a complete [`NormalizedSession`].
    ///
    /// Blank lines are ignored; malformed lines increment
    /// [`NormalizedSession::skipped_malformed_lines`] without aborting the session.
    fn parse_lines<'a, I>(&self, session_id: &str, lines: I) -> NormalizedSession
    where
        I: IntoIterator<Item = &'a str>,
        Self: Sized,
    {
        parse_lines_with(self, session_id, lines)
    }

    /// Stream and normalize a [`BufRead`] JSONL source into a [`NormalizedSession`].
    ///
    /// # Errors
    ///
    /// Returns [`crate::TraceError::Io`] if reading from `reader` fails.
    fn parse_reader<R: BufRead>(&self, session_id: &str, reader: R) -> Result<NormalizedSession>
    where
        Self: Sized,
    {
        parse_reader_with(self, session_id, reader)
    }
}

/// Normalize an iterator of lines using any [`TraceNormalizer`] (including trait objects).
pub fn parse_lines_with<'a, N, I>(normalizer: &N, session_id: &str, lines: I) -> NormalizedSession
where
    N: TraceNormalizer + ?Sized,
    I: IntoIterator<Item = &'a str>,
{
    let mut builder = TrajectoryBuilder::new(normalizer.name(), session_id);
    for raw_line in lines {
        let trimmed = raw_line.trim_end_matches(['\r', '\n']);
        if trimmed.trim().is_empty() {
            continue;
        }
        match normalizer.parse_line(trimmed) {
            Ok(parsed) => builder.push_parsed_line(parsed),
            Err(_) => builder.record_malformed_line(),
        }
    }
    builder.finish()
}

/// Stream and normalize a [`BufRead`] JSONL source using any [`TraceNormalizer`].
///
/// # Errors
///
/// Returns [`crate::TraceError::Io`] if reading from `reader` fails.
pub fn parse_reader_with<N, R>(
    normalizer: &N,
    session_id: &str,
    mut reader: R,
) -> Result<NormalizedSession>
where
    N: TraceNormalizer + ?Sized,
    R: BufRead,
{
    let mut builder = TrajectoryBuilder::new(normalizer.name(), session_id);
    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if !trimmed.trim().is_empty() {
            match normalizer.parse_line(trimmed) {
                Ok(parsed) => builder.push_parsed_line(parsed),
                Err(_) => builder.record_malformed_line(),
            }
        }
        line.clear();
    }
    Ok(builder.finish())
}

/// Create a normalizer for `harness`, falling back to [`GenericJsonlNormalizer`] for
/// custom or unrecognized (or feature-disabled) harness names.
pub fn create_normalizer(harness: &str) -> Box<dyn TraceNormalizer> {
    match harness {
        #[cfg(feature = "antigravity")]
        ANTIGRAVITY_HARNESS => Box::new(AntigravityNormalizer),
        #[cfg(feature = "claude-code")]
        CLAUDE_CODE_HARNESS | "claude_code" => Box::new(ClaudeCodeNormalizer),
        #[cfg(feature = "codex")]
        CODEX_HARNESS => Box::new(CodexNormalizer),
        #[cfg(feature = "cursor")]
        CURSOR_HARNESS => Box::new(CursorNormalizer),
        _ => Box::new(GenericJsonlNormalizer::new(harness)),
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use super::*;
    use crate::atif::AtifSource;

    #[test]
    fn create_normalizer_and_parse_reader_handle_malformed_and_blank_lines() {
        let normalizer = create_normalizer("grok-bot");
        assert_eq!(normalizer.name(), "grok-bot");

        let input = concat!(
            "\n",
            r#"{"role":"user","text":"hello"}"#,
            "\n",
            "not valid json\n",
            "[1, 2, 3]\n",
            r#"{"role":"assistant","text":"world","usage":{"input_tokens":10,"output_tokens":5}}"#,
            "\n"
        );
        let session = parse_reader_with(normalizer.as_ref(), "sess-1", Cursor::new(input)).unwrap();
        session.trajectory.validate().unwrap();
        assert_eq!(session.skipped_malformed_lines, 2);
        assert_eq!(session.trajectory.steps.len(), 2);
        assert_eq!(session.trajectory.steps[0].source, AtifSource::User);
        assert_eq!(session.trajectory.steps[0].message, "hello");
        assert_eq!(session.trajectory.steps[1].source, AtifSource::Agent);
        assert_eq!(session.trajectory.steps[1].message, "world");
        assert_eq!(
            session
                .trajectory
                .final_metrics
                .as_ref()
                .unwrap()
                .total_prompt_tokens,
            Some(10)
        );
    }

    #[cfg(feature = "claude-code")]
    #[test]
    fn create_normalizer_dispatches_claude_code() {
        for alias in ["claude-code", "claude_code"] {
            let normalizer = create_normalizer(alias);
            assert_eq!(normalizer.name(), CLAUDE_CODE_HARNESS);
            let parsed = normalizer
                .parse_line(r#"{"type":"progress","data":{}}"#)
                .unwrap();
            assert!(parsed.is_empty());
        }
    }
}
