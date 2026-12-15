---
id: 079
title: "One generic background-job scheduler"
area: backend
date: 2026-10-04
status: amended
enforced_by:
  - crates/core/src/services/ops/jobs/scheduler/tests.rs
---

# ADR-079: One generic background-job scheduler

## Rule

MAR-067 replaced the pile of ad-hoc `tokio` loops (scan tick, image
maintenance, download/HLS/remux cleanup, activity prune, subtitle warm) and the
scan-only `scan_schedules` table with one persisted, admin-visible scheduler.

### Decision

1. **One generic store.** `scheduled_tasks` holds every background task: a
   stable `kind`, a nullable `subject` scope ref (e.g. a library id), a typed
   `ScheduleSpec` (`Interval | Daily | Weekly`, ADR-024) stored as JSON, an
   `enabled` flag, run stamps, and a persisted `consecutive_failures`. A
   partial unique index enforces one task per `(kind, subject)`. `task_runs` is
   run history. Scans are `kind = "scan"`, `subject = library_id`; the
   per-library schedule API is a thin view over them.
2. **The engine only schedules/dispatches** (ADR-027). `SchedulerService`
   ticks, single-flights, computes the next window, records outcomes, and
   back-off after `MAX_CONSECUTIVE_FAILURES`. Work lives in `JobExecutor`s
   keyed by `kind` in an `ExecutorRegistry`; a failure never aborts the rest.
3. **One 60 s tick.** `main.rs` registers the executors, seeds the built-in
   global tasks idempotently, and runs one tick loop. Each due task dispatches
   in its own `tokio` task so a panicking executor cannot stop the engine. The
   only real-time loops kept are the 1 s/15 s party presence tasks (not
   scheduler candidates). Built-in cleanup tasks use a **fixed 30-minute
   cadence** (not derived from `hls`/`remux`/`downloads` TTLs as the old loops
   were) — operators lowering a TTL below 30 minutes accept up to that much
   extra cache residency.
4. **Admin-managed.** `GET/POST/PATCH/DELETE /admin/scheduled-tasks`,
   `POST …/{id}/run`, and `GET /admin/job-kinds` back the Scheduled tasks page;
   a typed schedule editor replaces the old per-library dialog.
5. **No backfill.** The migration creates both tables and drops `scan_schedules`
   (founding premise). Daily/Weekly evaluate in UTC; a timezone policy is a
   later decision.

### Deferred

- **Access schedules (MAR-109 + MAR-066)** are a separate **authorization**
  concern, not part of this engine — they share only time primitives.
- **Arbitrary cron** — typed schedules first; a cron crate needs its own
  justification (ADR-062).

### Amendment (2026-10-12)

Point 3's "`main.rs` registers the executors" is refined: a job is now a
declarative `Job` value (metadata + handler in one place, built with
`.interval()/.daily()/.subject()/.on()`), and every built-in lives in
`crates/core/src/services/ops/jobs/scheduler/builtins.rs` behind a single `builtin_jobs(JobDeps)`
catalog. `main.rs` registers the catalog:
`ExecutorRegistry::from_jobs(builtin_jobs(JobDeps { … }))`. Adding a job is a
factory plus one line in `builtin_jobs` — no change to `scheduler/mod.rs`,
`services/mod.rs`, or `main.rs`. The module was split (ADR-075) into
`job.rs` (the descriptor + `JobExecutor` trait), `registry.rs`, `engine.rs`
(ticks/dispatch/CRUD), and `builtins.rs`.

This also sets the seam for the deferred **background queue**: the `Job` catalog
is the shared resolver a queue will dispatch through, and `JobContext::config`
is the payload slot (`Job` gains `retry`/`concurrency`/`priority` when that
lands). The queue engine and a leaf `mariner-jobs` crate (holding the pure
primitives) are the follow-up, per ADR-073's earning-a-crate bar. The queue
engine is tracked as **MAR-160**; the downloads redesign that consumes it is
**MAR-161**.

### Amendment (2026-10-28)

The queue shipped (ADR-088): no `mariner-jobs` crate (ADR-073 §7), storage
stays split (`scheduled_tasks` = recurrence, `jobs` = one-off), the catalog is
shared via `.queue(QueuePolicy)`, and the scheduler module moved to
`ops/jobs/scheduler` behind a path-preserving façade. The trickplay/marker/probe
pools keep their own dispatch until the MAR-160 follow-up.

## Enforcement

- `crates/core/src/services/ops/jobs/scheduler/tests.rs` — the tests that prove this decision.
