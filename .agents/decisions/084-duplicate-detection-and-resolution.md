---
id: 084
title: "Duplicate detection is identity-first; resolutions persist and are undoable"
area: backend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/api/src/routes/ops/admin.rs
---

# ADR-084: Duplicate detection is identity-first; resolutions persist and are undoable

## Rule

Duplicate detection v1 compared only `(size, duration_seconds)`, which both
misses same-title files encoded differently and cannot be resolved durably —
"keep" was component state that evaporated on reload. This ADR fixes both.

## Rules

- **Detection is identity-first**, in tiers:
  1. same `(provider, provider_id)` (same title, any encode);
  2. same `(size, duration_seconds)` for unenriched rows.
  Each group names the tier it was formed by (`identity` / `size_duration`).
  A content-fingerprint tier (the sampled subtitle hash) is a planned
  follow-up: it needs a probe-computed hash column and is deferred so v0.1.0
  pays no probe IO cost — identity already catches same-title duplicates, and
  size+duration still covers unenriched rows.
- **One resolution action, persisted.** A duplicate group is resolved by a
  `duplicate_resolutions` row keyed by a stable canonical `group_key`:
  acknowledge (keep both) or remove selected members. Resolved groups leave
  the queue and do not return on rescan.
- **Membership is validated server-side, and removal is atomic.** The server
  derives the group's members from `group_key` and rejects any requested id
  that is not a member (or an empty `remove`). The member deletes and the
  resolution write run in one write-actor savepoint, so they can never diverge.
- **Removal is database-only.** Resolving with "remove" deletes the item's DB
  rows and server caches (the teardown reuses the item delete path); the file
  on disk is never touched. Bit-perfect file deletion is a separate decision.
- **Resolutions are undoable.** A subtle, collapsed "Resolved" list lets an
  admin revert an acknowledgement, which restores the group to the queue. A
  removal cannot be reverted: its member rows are gone (the files were never
  touched), so the server rejects that undo and the UI disables it.

## Consequences

- The duplicate capability lives in `ops/duplicates.rs` (`DuplicateService`);
  detection stays out of unrelated health code.
- A future fingerprint tier adds a probe-computed hash column; the resolution
  table and API need no change.

## Enforcement

- `crates/api/src/routes/ops/admin.rs` — the tests that prove this decision.
