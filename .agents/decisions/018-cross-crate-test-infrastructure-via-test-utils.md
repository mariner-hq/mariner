---
id: 018
title: "Cross-crate test infrastructure via `test-utils` feature"
status: amended
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-018.sh
---

# ADR-018: Cross-crate test infrastructure via `test-utils` feature

## Rule

When crate A needs access to crate B's test helpers (in-memory DB pool,
clock stubs, factory functions), crate B gates those helpers behind a
`test-utils` feature:

```toml
[features]
test-utils = ["sqlx/migrate", "sqlx/macros"]
```

And wraps the module:

```rust
#[cfg(any(test, feature = "test-utils"))]
pub mod test_support;
```

Crate A enables it in `[dev-dependencies]` only -- never in
`[dependencies]` -- so production builds never compile test code:

```toml
[dev-dependencies]
mariner-core = { path = "../core", features = ["test-utils"] }
```

This is the single sanctioned pattern for cross-crate test sharing in
this workspace. Do not invent a second mechanism (e.g. a separate
`test-utils` crate, `#[cfg(test)]` re-exports in `lib.rs`, or a build
script that copies helpers).

**Amendment (2026-08-17):** `mariner-bench` enables `test-utils` in its
`[dependencies]` (not `[dev-dependencies]`) — the bench binary is dev
infrastructure that seeds/queries repositories directly, and it must link
against them in release builds. Because feature unification applies across
the workspace, every workspace build then re-exports the repo layer as
`pub`; the production-mode `cargo check -p api` gate (ADR-032) is the
accepted mitigation and the API surface is verified against it on every
change. This is the single sanctioned exception.

**Amendment (2026-10-03):** `test-utils` becomes per-crate: db owns the
seed factories, media owns subprocess fixtures, and core's feature forwards
to both as the single facade. Pool init and migrations move into
`mariner-db`. The 2026-08-17 bench exception is retired: with repos
unconditionally `pub` inside db (ADR-073), the release bench binary reaches
repositories without `test-utils`, and its `#[cfg(test)]` seeds use db's
`test-utils` from `[dev-dependencies]`.

## Enforcement

- `scripts/adr/guards/adr-018.sh` — enforces this decision.
