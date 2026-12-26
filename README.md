# agent-trace-rs

Pure Rust libraries (`unsafe_code = "forbid"`, no FFI) for [ATIF-v1.8](https://github.com/laude-institute/harbor) coding-agent trajectory modeling, multi-harness JSONL normalization, and incremental trace tailing (Claude Code, Codex, Cursor, Antigravity, and generic JSONL).

## Workspace Crates

- `crates/agent-trace-core`: Pure, zero-I/O ATIF-v1.8 schema types, session metadata aggregation, trajectory serialization, and multi-harness JSONL normalization.
- `crates/agent-trace-tail`: Multi-harness trace stream discovery, rewrite-aware watermark state, and incremental JSONL delta reading.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
