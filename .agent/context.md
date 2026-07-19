# Codebase Context

Last updated: 2026-07-19 (after MAR-001)

## Current state
Cargo workspace with three member crates bootstrapped:

```
crates/core/      — lib crate, stub only (//! doc comment)
crates/api/       — lib crate, stub only (axum + tokio deps added)
crates/mariner/   — binary crate, prints "Mariner starting..." and exits
```

Root files: `Cargo.toml` (workspace), `.gitignore`, `rust-toolchain.toml`,
`LICENSE-MIT`, `LICENSE-APACHE`, `README.md`.

Nothing beyond the skeleton exists yet — no scanning, no HTTP routes, no
database schema, no configuration system.

## Known environment facts
- Language/toolchain: Rust, stable channel (pinned via `rust-toolchain.toml`)
- Verified: `cargo build --workspace`, `cargo check --workspace`, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all pass
- Binary `mariner` prints start message and exits cleanly
- Web framework: Axum (ADR-002)
- Database: SQLite via sqlx — migrations in `migrations/` (ADR-003)
  (not yet set up — MAR-003)
- Error handling: `thiserror` in core, `anyhow` at the api/mariner boundary
  (ADR-006)
- Licensing: dual MIT / Apache-2.0 (ADR-007)
- Metadata providers: pluggable trait in core (ADR-005)
- Agent: Zed Agent Panel, DeepSeek provider (ADR-010)

## Known issues / gotchas
(Empty until the first real gotcha shows up — don't invent placeholders.)
