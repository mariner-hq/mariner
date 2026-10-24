---
id: 001
title: "Workspace structure"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-001.sh
---

# ADR-001: Workspace structure

## Rule

Cargo workspace, three crates:
  crates/core    -- package `mariner-core`, scanning, metadata, library domain model
  crates/api     -- Axum HTTP layer, streaming, OpenAPI
  crates/mariner -- binary crate, wires everything into one executable
Single binary output is the north star -- `cargo build --release` at the
workspace root must produce one runnable artifact. Nothing gets a second
binary target without a new ADR.

> **Naming note**: The `crates/core` directory's *package* name is
> `mariner-core`, not `core`. A crate named `core` shadows Rust's standard
> `::core` library in doc-test compilation and breaks macros that generate
> absolute paths like `::core::fmt::...` (e.g. `thiserror`). Always refer to
> this crate as `mariner-core` in dependency declarations.

**Amendment (2026-09-02, MAR-045):** developer/lab tooling that must never
ship is consolidated in `mariner-bench` (the sanctioned dev-infrastructure
crate — ADR-018 enables its `test-utils` core access for exactly this
purpose). `marker_detect` (`crates/mariner-bench/src/bin/marker_detect.rs`,
cargo auto-discovered as a second target of that package) is the
marker-detection corpus/eval harness: a standalone CLI that extracts audio
windows, fingerprints, and runs the detector against a `ground-truth.json`,
printing per-show/season recall tables plus an A/B knob over the min-run-
length floor. It shares `mariner-core`'s detection code but is NOT part of
the distribution (`scripts/release.sh` ships only `--bin mariner`) and
never runs in the server path. The `mariner` package itself keeps exactly
one binary — the server; no lab binary may live there.

**Amendment (2026-10-03):** the workspace grows beyond the three crates
above to the leaf-crate graph in ADR-073: `crates/db`, `crates/providers`,
`crates/media`, `crates/markers`, `crates/naming`, and `crates/types` join
`crates/core`. `crates/core` remains the orchestration crate. The
single-binary rule still holds.

## Enforcement

- `scripts/adr/guards/adr-001.sh` — enforces this decision.
