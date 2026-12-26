---
id: 074
title: "Data lifecycle -- RESTRICT by default, CASCADE exceptions, explicit retention"
status: accepted
area: backend
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-074.sh
---

# ADR-074: Data lifecycle -- RESTRICT by default, CASCADE exceptions, explicit retention

## Rule

The schema and docs previously cited ADR-011 (human confirmation) for two
unrelated policies it never stated: foreign-key delete behaviour and
activity-feed retention. This ADR gives the data-lifecycle policy its real
home.

## Rules

- **`ON DELETE RESTRICT` is the default.** A row that owns referenced data
  does not disappear and silently orphan or erase it; deletion is an
  explicit, ordered operation.
- **CASCADE is a deliberate exception, never a default.** It is reserved for
  rows that have no identity of their own and whose lifetime is strictly
  bounded by their parent -- for example a per-user `playback_state` row or a
  `user_favorites` row. Each exception is named here as it is introduced.
  - **No-FK provenance exception:** `downloads.subtitle_track_id` records which
    subtitle track was burned into a cached offline rendition. It carries no
    foreign key by design — the column is provenance for an already-rendered
    artifact, and the referenced track may be re-discovered or removed
    independently of the file. Neither `RESTRICT` (blocks legitimate track
    deletion) nor `SET NULL` (loses the provenance) is the right behaviour.
- **Retention is explicit.** Append-only logs state their window and cap;
  the background prune task enforces them, not the write path. The activity
   feed keeps the newest 10,000 rows or 30 days, whichever is smaller. The
   scheduler's `task_runs` keeps the newest 50 per task, pruned after each run.
- **Named exceptions (2026-10-10):** `devices.user_id` and `task_runs.task_id`
  CASCADE with their parent (a device/run has no identity without it);
  `sessions.device_id` and `devices.merged_into_id` are `ON DELETE SET NULL`
  (the link is history, not identity). `scheduled_tasks.subject` carries no FK,
  so the library-delete path removes its scan task explicitly
  (`execute_delete_library`).
- **Theme-pointer exception (2026-11-28):** `profiles.theme_id` and
  `theme_state.active_theme_id` name a theme package but carry no foreign key.
  Built-in package ids are embedded in the binary, not rows, so an FK is
  impossible; a deleted upload degrades to the boot resolution fallback
  (user → persona → system default), never a dangling required reference.
  `theme_state` is a singleton (`id = 'active'`).
- **No silent destructive deletes.** Anything that removes user-visible data
  goes through ADR-011's human-confirmation bar.

## Consequences

- FK policy is a decided question with one home, not folklore.
- The delete order for any RESTRICT chain must be handled explicitly by the
  caller.

## Enforcement

- `scripts/adr/guards/adr-074.sh` — enforces this decision.

## Amendments

- 2026-12-26 — `playback_sync.user_id` and `playback_sync.media_item_id`
  cascade with the account and media item respectively. A history reset removes
  playback state and play counts but retains one fence and at most one receipt
  per pair for the parents' lifetime so delayed offline writes stay stale.

- 2026-10-30 — named exceptions for the on-demand queue:
  `jobs.owner_user_id` and `job_runs.job_id` cascade with their owner (a one-off
  job and its attempts have no identity without it). `job_runs` is capped at 50
  per job, and terminal jobs are pruned after 7 days by the queue's hourly
  retention pass.
