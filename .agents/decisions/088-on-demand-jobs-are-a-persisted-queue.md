---
id: 088
title: "On-demand work is a persisted queue; scheduled tasks are recurrence only"
area: backend
date: 2026-10-28
status: accepted
enforced_by:
  - crates/db/src/models/job/tests.rs
---

# ADR-088: On-demand work is a persisted queue; scheduled tasks are recurrence only

## Rule

1. **One catalog, two engines.** Recurring and one-off work resolve through the
   same `Job`/`JobExecutor` catalog and `ExecutorRegistry`. `JobContext` carries
   the run origin (`Scheduled` | `Queued`), a progress reporter and a cancel
   token; scheduled runs receive a no-op reporter and a never-cancelled token.
   `run_now` on a queueable kind enqueues instead of dispatching directly.
2. **`jobs` is the queue's source of truth.** Status, priority, availability,
   attempts, interruptions, progress, waiting reason and cancellation are
   persisted. There is no in-memory-only queue and no work is lost on restart.
3. **Claims and verdicts are guarded transitions.** A claim requires
   `status = 'queued'`; a terminal verdict requires `status = 'running'`. A
   cancellation therefore can never be overwritten by a late handler result.
4. **Interruptions are not attempts.** `attempts` counts runs that produced a
   verdict. A claim lost to process death increments `interruptions` instead,
   does not consume `max_attempts`, and is bounded by `max_interruptions`; boot
   reconciliation requeues or terminally fails the row.
5. **The dispatcher is event-driven.** It wakes on enqueue/cancel/capacity and
   on a computed next-availability instant. It performs no database work while
   the queue is empty (idle wakeups are part of the product's power budget).
6. **Retry resets the same row.** Id, dedupe key and domain references are
   stable; each attempt is appended to `job_runs`, never rewritten.
7. **Dedupe is active-scoped.** A partial unique index on `dedupe_key` covers
   `queued`/`running` only, so completed work never blocks a fresh request.
8. **Progress is numbers, not prose.** `progress_done`/`progress_total`/
   `progress_unit`/`progress_rate` plus a `WaitingReason` enum are persisted;
   user-facing text (percentages, ETA, "waiting for playback") is rendered by
   the web client (ADR-051).
9. **Artifacts own their rows.** A job never stores domain payloads beyond the
   opaque `config` JSON; domain rows reference `jobs(id)`. A job is not pruned
   while a live artifact references it.
10. **The queue lives in core.** Persisted vocabulary is in `mariner-types`
    (ADR-073 §6), the model/repository in `mariner-db`, the engine in
    `core/services/ops/jobs`. No `mariner-jobs` crate: it fails ADR-073 §7's
    earning-a-crate bar. This supersedes ADR-079's "likely shape" note.

## Enforcement

- `crates/db/src/models/job/tests.rs` — claim ordering and guarded transitions,
  interruption accounting, same-row retry, dedupe scoping, active-only progress.
- The queue engine tests (landing with `services/ops/jobs/queue`) extend this to
  dispatch, cancellation and boot reconciliation.
- `crates/core/src/services/ops/jobs/scheduler/tests.rs` proves the scheduler still
  behaves identically through the shared catalog.

## Consequences

- A restart no longer loses or double-counts in-flight work, and the admin can
  observe, cancel and retry it.
- Idle servers do no queue I/O, so the low-power profile is preserved.
- The former ad-hoc pools (`TrickplayWorkerPool`, `MarkerWorkerPool`,
  `ProbeWorkerPool`) are gone: trickplay, marker analysis and probe now run as
  catalog kinds (2026-11-29). Domain tables remain the pending-set source.
- A second storage table (`jobs`) exists next to `scheduled_tasks`; that is the
  price of two genuinely different lifecycles, not accidental duplication.

## Amendments

- 2026-10-28 — initial decision. Downloads (MAR-161) is the first consumer:
  `download_transcode` runs one prepared copy per permit, reports `us`
  progress, and is parked by the politeness gate; the original-file path
  bypasses the queue. A 12 h wall-clock cap prevents a wedged encoder holding
  the kind's only permit forever.
- 2026-10-30 — production-readiness review: retention is now enforced (terminal
  jobs older than 7 days, hourly), job events carry no identities, and
  percentage rendering is client-side.
- 2026-11-01 — the admin panel polls the list (2 s while a row is active).
  The queue emits no public events: progress and state live on the job row and
  are read through the admin list, so no job activity reaches non-admin
  accounts.
- 2026-11-29 — `trickplay`, `marker_analysis` and `probe` joined the catalog and
  the bespoke pools were deleted. Politeness is evaluated per candidate row so
  the watched item can run during playback (`WATCHED_PRIORITY`); parked work
  still holds no slot. `[jobs] max_concurrent` defaults to 8 to leave room for
  the probe pass, and probe carries the highest background priority.
