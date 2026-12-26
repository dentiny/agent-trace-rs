# agent-trace-rs

Pure safe Rust libraries (`#![forbid(unsafe_code)]`, zero FFI) for [ATIF-v1.8](https://github.com/laude-institute/harbor) coding-agent trajectory modeling, multi-harness JSONL normalization, and rewrite-aware incremental trace tailing.

## Workspace Crates

- **`agent-trace-core`** (`crates/agent-trace-core`): Zero-I/O ATIF-v1.8 schema types, structural validation, session metadata aggregation (`TrajectoryBuilder`), and pluggable multi-harness JSONL normalizers.
- **`agent-trace-tail`** (`crates/agent-trace-tail`): Local trace stream discovery, 4KB-prefix SHA-256 rewrite detection, resumable `FileWatermarkState` cursors, and incremental JSONL delta readers (including multi-chunk directory streams).

## Supported Harnesses & Cargo Features

Both crates expose identical opt-in Cargo features (with `default = ["all-harnesses"]`):

| Feature | Harness ID | Default Root | Session ID / Layout Notes |
| --- | --- | --- | --- |
| `claude-code` | `claude-code` | `~/.claude/projects` | Groups `<parent>/subagents/*.jsonl` under `<parent>` |
| `codex` | `codex` | `~/.codex/sessions` | Extracts trailing UUID from `rollout-...-<uuid>.jsonl` (`agent-trace-tail` gates `uuid` behind this feature) |
| `cursor` | `cursor` | `~/.cursor/projects` | Filters default layout to `*/agent-transcripts/**`; groups nested subagents under the session directory |
| `antigravity` | `antigravity` | `~/.gemini/antigravity` | Treats `<session>/chunks/transcript_full/*.jsonl` as a single ordered multi-chunk stream with cross-chunk carry-over |
| *(always on)* | any custom name | explicit `root_dir` | Falls back to `GenericJsonlNormalizer` / `GenericJsonlTailer` |

To compile only specific harnesses:

```toml
[dependencies]
agent-trace-core = { version = "0.1", default-features = false, features = ["claude-code", "codex"] }
agent-trace-tail = { version = "0.1", default-features = false, features = ["claude-code", "codex"] }
```

## Quick Start

### 1. Normalize a JSONL trace into ATIF-v1.8 (`agent-trace-core`)

```rust
use std::fs::File;
use std::io::BufReader;

use agent_trace_core::{create_normalizer, normalizer::parse_reader_with};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = File::open("session.jsonl")?;
    let normalizer = create_normalizer("claude-code");
    let session = parse_reader_with(normalizer.as_ref(), "sess-1", BufReader::new(file))?;

    session.trajectory.validate()?;
    println!("{}", session.trajectory.to_json()?);
    Ok(())
}
```

### 2. Discover, incrementally tail, and normalize (`agent-trace-tail` + `agent-trace-core`)

```rust
use std::collections::HashMap;

use agent_trace_core::{create_normalizer, TrajectoryBuilder};
use agent_trace_tail::{discover_streams, read_deltas, FileWatermarkState};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Auto-discover all compiled-in built-in harnesses under the current user's home directory.
    let streams = discover_streams(None, None, None)?;

    // Persist `watermarks` (serde-serializable) across runs to resume incrementally.
    let mut watermarks: HashMap<String, FileWatermarkState> = HashMap::new();
    let batch = read_deltas(&streams, &watermarks)?;
    for wm in batch.updated_watermarks {
        watermarks.insert(wm.file_key.clone(), wm);
    }

    let mut builders: HashMap<(String, String), TrajectoryBuilder> = HashMap::new();
    for delta in &batch.lines {
        let normalizer = create_normalizer(&delta.harness);
        let builder = builders
            .entry((delta.harness.clone(), delta.session_id.clone()))
            .or_insert_with(|| TrajectoryBuilder::new(&delta.harness, &delta.session_id));
        match normalizer.parse_line(&delta.line) {
            Ok(parsed) => builder.push_parsed_line(parsed),
            Err(_) => builder.record_malformed_line(),
        }
    }

    for ((harness, session_id), builder) in builders {
        let traj = builder.build_trajectory();
        println!("{harness}/{session_id}: {} steps", traj.steps.len());
    }
    Ok(())
}
```

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-features --all-targets -- -D warnings
cargo test --workspace --all-features
cargo test -p agent-trace-core --no-default-features
cargo test -p agent-trace-tail --no-default-features
```
