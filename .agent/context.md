# Codebase Context

Last updated: 2026-07-19 (after MAR-002)

## Current state
Cargo workspace with three member crates bootstrapped:

```
crates/core/      — package `mariner-core`, config system (MAR-002), scanning, metadata, library domain model
crates/api/       — lib crate, stub only (axum + tokio deps added)
crates/mariner/   — binary crate, prints "Mariner starting..." and exits
```

Root files: `Cargo.toml` (workspace), `.gitignore`, `rust-toolchain.toml`,
`LICENSE-MIT`, `LICENSE-APACHE`, `README.md`.

## Configuration system (`crates/core/src/config.rs`)

Three-layer precedence (later overrides earlier):
1. **Built-in defaults** — hardcoded `Default` impls
2. **TOML config file** — optional `mariner.toml` in CWD, or explicit path
3. **Environment variables** — prefixed `MARINER_`, double-underscore (`__`)
   separates nested keys (e.g. `MARINER_SERVER__PORT`)

### Config struct covers:
- **Server** — bind address (default `127.0.0.1`) and port (default `8096`,
  matching Jellyfin's default for config compatibility)
- **Libraries** — `Vec<PathBuf>`, empty by default; semicolon-separated via env var
- **Database** — path (default `./data/mariner.db`)
- **Log level** — enum `LogLevel` (default `Info`)

### `Config::load(path: Option<&Path>) -> Result<Config, ConfigError>`
- `Some(path)` — file must exist or returns `ConfigError::FileNotFound`
- `None` — tries `mariner.toml` silently; absent file is not an error
- TOML parse errors return `ConfigError::ParseError` with a descriptive message
- Invalid env var values return `ConfigError::InvalidEnvVar` — never panics

### Error type: `ConfigError`
- Uses `#[derive(thiserror::Error)]` with `#[error(...)]` format strings

## Known environment facts
- Language/toolchain: Rust, stable channel (pinned via `rust-toolchain.toml`)
- Verified: `cargo build --workspace`, `cargo check --workspace`, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all pass
- Binary `mariner` prints start message and exits cleanly
- Web framework: Axum (ADR-002)
- Database: SQLite via sqlx — migrations in `migrations/` (ADR-003)
  (not yet set up — MAR-003)
- Error handling: `thiserror` in core (used by ConfigError), `anyhow` at
  the api/mariner boundary (ADR-006)
- Licensing: dual MIT / Apache-2.0 (ADR-007)
- Metadata providers: pluggable trait in core (ADR-005)
- Agent: Zed Agent Panel, DeepSeek provider (ADR-010)

## Known issues / gotchas
- **Crate name collision — do not name a crate `core`**: The `config` module in
  MAR-002 was originally in a crate named `core`. When `rustdoc` compiles
  doctests, it injects the crate into scope under its package name — so a crate
  named `core` shadows the real `::core` standard-library crate. Any macro that
  generates absolute paths like `::core::fmt::...` (e.g. `thiserror::Error`,
  `serde::Deserialize` in some configurations) breaks with spurious
  "cannot find ... in `core`" errors. Fixed by renaming the package to
  `mariner-core`.
  Watch for this in any future crate: avoid package names that collide with
  Rust's prelude or std crates (`std`, `core`, `alloc`, `proc_macro`, `test`).
- **Parallel test env-var pollution**: Tests that set `MARINER_` env vars use
  a global `Mutex` (`ENV_LOCK`) to serialise access, since `std::env::set_var`
  is documented as unsafe in multi-threaded contexts.
