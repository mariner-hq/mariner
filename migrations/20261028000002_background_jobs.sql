-- MAR-160: on-demand job queue (ADR-088).
--
-- `scheduled_tasks` owns *recurrence*; this table owns one-off work:
-- user- or system-triggered jobs with priority, durable attempts, progress,
-- and cancellation. Both engines resolve through the same `Job` catalog, but
-- the storage lifecycles differ enough (unique kind+subject vs many one-off
-- rows; run stamps vs a live progress cursor) that they stay separate tables.
--
-- Design decisions:
--   - `attempts` counts runs that produced a verdict (success, error, timeout,
--     panic, cancel). A claim lost to process death is NOT a verdict: boot
--     reconciliation decrements `attempts` and increments `interruptions`, so a
--     routine restart never consumes a retry budget. `max_interruptions` is the
--     separate loop guard (default 2) that stops a crash-looping job.
--   - `dedupe_key` is unique only across active rows, so a completed job never
--     blocks a fresh request; the service reuses a ready artifact instead.
--   - The claim index leads with `priority DESC` to match the dispatcher's
--     ORDER BY exactly. It is partial (`status = 'queued'`) so terminal history
--     never enters it; `crates/db/src/models/job/tests.rs` asserts the plan.
--   - `owner_user_id` CASCADEs with the account: a deleted user's one-off jobs
--     have no independent identity worth preserving (ADR-074, allowlisted).
--   - `job_runs` mirrors `task_runs`: one row per attempt, bounded history, and
--     it cascades with the job.
--   - No `waiting_reason` enum constraint in SQL: the vocabulary is owned by
--     `mariner_types::WaitingReason` (ADR-073 §6) and decoded strictly.

CREATE TABLE jobs (
    id                TEXT PRIMARY KEY NOT NULL,
    kind              TEXT NOT NULL,
    subject           TEXT,
    config            TEXT NOT NULL DEFAULT '{}',
    status            TEXT NOT NULL,
    priority          INTEGER NOT NULL DEFAULT 0,
    available_at      INTEGER NOT NULL,
    attempts          INTEGER NOT NULL DEFAULT 0,
    max_attempts      INTEGER NOT NULL DEFAULT 0,
    interruptions     INTEGER NOT NULL DEFAULT 0,
    max_interruptions INTEGER NOT NULL DEFAULT 2,
    dedupe_key        TEXT,
    owner_user_id     TEXT REFERENCES users(id) ON DELETE CASCADE,
    progress_done     INTEGER,
    progress_total    INTEGER,
    progress_unit     TEXT,
    progress_rate     REAL,
    waiting_reason    TEXT,
    error             TEXT,
    cancel_requested  INTEGER NOT NULL DEFAULT 0,
    created_at        INTEGER NOT NULL,
    started_at        INTEGER,
    finished_at       INTEGER,
    updated_at        INTEGER NOT NULL
);

-- Dispatcher claim order — see the header note.
CREATE INDEX idx_jobs_claim
    ON jobs(priority DESC, available_at, created_at) WHERE status = 'queued';

-- At most one active job per dedupe key (coalescing double-submits).
CREATE UNIQUE INDEX idx_jobs_dedupe_active
    ON jobs(dedupe_key)
    WHERE dedupe_key IS NOT NULL AND status IN ('queued', 'running');

-- Per-user job history / admin filtering.
CREATE INDEX idx_jobs_owner ON jobs(owner_user_id, created_at DESC);

-- Admin list ordering (newest first, with the id tiebreaker the query uses).
CREATE INDEX idx_jobs_created ON jobs(created_at DESC, id DESC);
CREATE INDEX idx_jobs_status_created ON jobs(status, created_at DESC, id DESC);
CREATE INDEX idx_jobs_kind_created ON jobs(kind, created_at DESC);

-- Terminal-prune scan (finished_at) — the hourly retention pass.
CREATE INDEX idx_jobs_finished ON jobs(status, finished_at);

-- One row per dispatched attempt: the "Attempt N of M" history the admin queue
-- panel reads. `status` here is diagnostic (`succeeded|failed|cancelled|
-- interrupted`) and deliberately independent of `jobs.status`.
CREATE TABLE job_runs (
    id          TEXT PRIMARY KEY NOT NULL,
    job_id      TEXT NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    attempt     INTEGER NOT NULL,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    status      TEXT NOT NULL,
    error       TEXT,
    summary     TEXT
);

CREATE INDEX idx_job_runs_job ON job_runs(job_id, started_at DESC);
