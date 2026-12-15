---
name: Pull request
about: Propose a change to Mariner
---

## Task reference

<!-- Which MAR task (e.g. MAR-042) does this PR implement, if any? If none,
describe the problem you're solving instead. -->

Closes MAR-

## What changed

<!-- A short description of the change and why it's done this way. If this PR
touches a design decision, it should be linked to an ADR entry in
.agents/decisions/README.md or a proposal in this PR's description. -->

## Checklist

- [ ] I read `CONTRIBUTING.md` and the conventions it links to (ADRs in
      `.agents/decisions/README.md`).
- [ ] I read the relevant sections of `docs/architecture.md` before changing
      code it describes.
- [ ] Tests cover the new behavior and edge cases (ADR-013 -- mandatory; ask
      before dropping tests, don't assume).
- [ ] Tests are named descriptively and placed per project convention.
- [ ] `bash scripts/verify.sh` passes locally: `cargo check --workspace`,
      `cargo fmt --all -- --check`,
      `cargo clippy --workspace --all-targets -- -D warnings`,
      `cargo test --workspace`.
- [ ] Docs are in sync (ADR-012): any new config fields are in
      `mariner.toml.example`, architecture-affecting changes updated
      `docs/architecture.md`, and `.agents/context.md` reflects the new
      state (plus the project tracker if the change maps to a tracked
      issue).

<!-- Check the boxes that apply to this PR (leave others unchecked and explain
in the PR body if a checked item isn't obvious): -->

- [ ] **Config fields changed** -- I followed the config-field anti-drift
      checklist: TOML placement in `mariner.toml.example` (top-level before the
      first `[section]`; section fields inside their section), env vars
      registered in `MARINER_ENV_VARS` in `crates/core/src/config.rs`, and
      `test_example_toml_structure` extended to cover the new field.
- [ ] **API surface changed** -- new/changed endpoints and DTOs are registered
      in the utoipa OpenAPI spec (ADR-028); additive-only within `/api/v1`,
      with no breaking changes (a break requires a new version prefix).
- [ ] **Schema changed** -- migration added under `migrations/`, applied via
      `sqlx migrate`, and the ERD in `docs/architecture.md` §3 updated.
- [ ] **New dependency added** -- license is compatible with the dual
      MIT/Apache-2.0 posture (see the ffmpeg/GPL boundary in CONTRIBUTING.md)
      and the rationale is stated here.
- [ ] **ffmpeg/ffprobe touched** -- external binaries stay unbundled
      (ADR-029): resolved from PATH, clean error when missing, documented in
      `docs/packaging.md`.

## How I verified

<!-- What did you actually run and what did you see? Commands + results. -->

## Screenshots / logs (if applicable)

<!-- Request logs carry an x-request-id -- include it when sharing logs. -->
