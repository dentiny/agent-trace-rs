# agent-trace-rs

Rust library for [ATIF-v1.8](https://github.com/laude-institute/harbor) coding-agent trajectory modeling and multi-harness JSONL trace normalization (Claude Code, Codex, Cursor, Antigravity, and generic JSONL).

## Workspace Crates

- `crates/agent-trace-core`: Pure Rust ATIF-v1.8 schema types, session metadata aggregation, trajectory serialization, and multi-harness normalization.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```
