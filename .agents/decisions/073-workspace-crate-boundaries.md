---
id: 073
title: "Workspace crate boundaries"
status: amended
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-073.sh
---

# ADR-073: Workspace crate boundaries

## Rule

The workspace is one crate per concern with a strictly downward graph:
`mariner (bin) -> api -> core -> leaves -> types`. The concrete edge table
lives in `scripts/check-crate-graph.sh`; it is the source of truth and is
enforced in `verify` and CI. This ADR supersedes ADR-021's coarse layers and
ADR-023's `pub(crate)` repository mechanism.

1. **Direction:** leaves never depend on each other, on core, or on api.
   `mariner-bench` depends only on the narrowest crates it needs.
2. **Core is the composition root.** It maps leaf results, persists through
   db, and publishes events. Leaves return plain data and never touch the
   `EventBus` or `AppState`.
3. **Each leaf owns its config section** (`Default` + serde). Core composes the
   sections; env overlay, validation, precedence, `EDITABLE_SETTINGS`,
   `ConfigStore`, and `find_setting_def` stay in core.
4. **Leaf contract:** no Mariner dependency except `mariner-types`; no DB
   except db; no network except providers; no subprocess except media.
   `mariner-media` may expose `tokio::process` handles in public signatures
   (the only tokio exception).
5. **`api` depends on `core` only**, through explicit type-level `pub use`
   lines (no globs, no module re-exports, no `repo` paths). Binary-only items
   live in core's `boot` module re-exported by name. The graph script also
   asserts `crates/api` never references `mariner_core::boot`.
6. **Persisted => types.** Any type in a db model, column, or JSON blob lives
   in `mariner-types` (interchange tier).
7. **Earning a crate (ADR-059):** a second consumer, isolating heavy/niche
   deps, a pure algorithm with a large test corpus, or measured compile pain.
   Features are not a reason. No `mariner-util` without a natural owner.
8. **`test-utils` (ADR-018)** is per crate: db owns seed factories, media owns
   subprocess fixtures, core forwards both as the single facade so `api` keeps
   one dev-dependency on core.
9. **`mariner-types` and sqlx.** `id_type!` and shared enums implement sqlx
   traits in `mariner-types` behind an optional `sqlx` feature only db turns
   on (orphan rule). Types is plain data; only dependency-free pure helpers
   that enforce/derive an invariant are allowed (e.g.
   `content_restriction`, `classify_chapter`, `normalize_name`).
10. **Unchanged:** single binary (ADR-001/029), no second binary in `mariner`,
    workspace-pinned `[workspace.dependencies]`.
11. **Shared functions live with their owner**, never in a leaf-to-leaf edge:
    `normalize_genre_name` -> db, `stable_hash` -> markers,
    `normalize_title` -> providers.

## Consequences

- A leaf change rebuilds only that leaf and its dependents.
- The graph is machine-checked, so the structure cannot decay silently.
- Pure restructure: no API, schema, config, or behavior change.

## Enforcement

- `scripts/adr/guards/adr-073.sh` — runs `scripts/check-crate-graph.sh`.

## Amendments

- 2026-10-04 — marker/HLS/download process code moved to `mariner-media`;
  core spawns no subprocess in production.
- 2026-10-04 — `mariner-subtitles` (pure native SRT/ASS→WebVTT) landed.
- 2026-10-04 — providers re-chartered to metadata + subtitle provider families;
  types helpers exception recorded.
