---
id: 032
title: "Monorepo verification is change-scoped"
status: amended
area: process
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-032.sh
---

# ADR-032: Monorepo verification is change-scoped

## Rule

Verification is proportional to the changed surface, and every gate is a
runnable script so local and CI runs cannot drift.

- `scripts/verify.sh` detects the changed paths and runs only the relevant
  gates. Scope classes: `rust`, `web`, `bridge` (API surface), `docs`.
- Each gate lives in `scripts/verify/<gate>.sh` and can be run alone:
  `rust-check`, `rust-fmt`, `rust-clippy`, `rust-test`, `rust-nextest`,
  `guards`, `crate-graph`, `web-typecheck`, `web-lint`, `web-test`,
  `web-build`, `openapi-drift`, `openapi-breaking`, `rust-coverage`,
  `web-coverage`.
- The plain Rust test gate uses `cargo-nextest` when it is installed and falls
  back to `rust-test` (`cargo test --workspace`) when it is not; the two cover
  the same tests (nextest runs doc-tests separately). `--all` and CI run the
  coverage gate, which selects the same runner internally, so the suite is
  never executed twice.
- Rust-only changes run the Rust gates. Web-only changes run the web gates.
  API/OpenAPI changes run the Rust gates, `openapi-drift`, `openapi-breaking`,
  and web typecheck+lint.
- `openapi-breaking` compares the base ref's spec with the current spec on
  pull requests and fails on `oasdiff` ERR or WARN changes; the sole override
  is the `api-breaking-change` PR label.
- `--all` runs every gate; `--only=` / `--skip=` select gates; `--serial`
  disables the default parallel scheduling. In `--all` (and CI), the coverage
  gates replace the plain test gates: the coverage command runs the same suite
  and enforces the floor, so the suite is never executed twice. Skipping a
  coverage gate falls back to the plain test gate.
- Independent gates run in parallel. Cargo gates share one target lock, so
  they run in a fixed order; formatting, ADR guards, and web gates do not
  wait for them.
- CI runs each gate as its own job (GitHub-hosted; runner minutes are not a
  constraint), including the coverage floors. Every CI job invokes the same
  `scripts/verify/*.sh` entry point a contributor runs locally.
- Slow, noisy, or nightly-only depth checks are scheduled and non-gating
  (`.github/workflows/miri.yml`, `.github/workflows/benchmarks.yml`): Miri and
  criterion never block a pull request and are never timing gates.
- Change scoping must never skip a gate relevant to the changed behavior.

## Enforcement

- `scripts/adr/guards/adr-032.sh` — asserts the entry point, gate scripts, and
  flags exist.
