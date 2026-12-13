-- Mariner 0.1.0 schema, entity `ops`.
--
-- Background execution and server operation: the on-demand job queue, its
-- attempt history, recurring scheduled tasks and their run history, database
-- backups, and the server-wide settings key/value store.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * jobs
--   * job_runs
--   * scheduled_tasks
--   * task_runs
--   * backups
--   * app_settings
--   * idx_jobs_claim
--   * idx_jobs_created
--   * idx_jobs_dedupe_active
--   * idx_jobs_finished
--   * idx_jobs_kind_created
--   * idx_jobs_owner
--   * idx_jobs_status_created
--   * idx_job_runs_job
--   * idx_scheduled_tasks_due
--   * idx_scheduled_tasks_kind
--   * idx_scheduled_tasks_kind_global
--   * idx_scheduled_tasks_kind_subject
--   * idx_task_runs_task
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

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

CREATE TABLE scheduled_tasks (
    id                   TEXT PRIMARY KEY NOT NULL,
    kind                 TEXT NOT NULL,
    subject              TEXT,
    config               TEXT NOT NULL DEFAULT '{}',
    schedule             TEXT NOT NULL,
    enabled              INTEGER NOT NULL DEFAULT 1,
    next_run_at          INTEGER,
    last_run_at          INTEGER,
    last_status          TEXT,
    last_error           TEXT,
    last_duration_ms     INTEGER,
    consecutive_failures INTEGER NOT NULL DEFAULT 0,
    created_at           INTEGER NOT NULL,
    updated_at           INTEGER NOT NULL
);

CREATE TABLE task_runs (
    id          TEXT PRIMARY KEY NOT NULL,
    task_id     TEXT NOT NULL REFERENCES scheduled_tasks(id) ON DELETE CASCADE,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    status      TEXT NOT NULL,
    summary     TEXT,
    error       TEXT
);

CREATE TABLE backups (
  id         TEXT PRIMARY KEY,          -- UUID v7 (ADR-030)
  file_path  TEXT NOT NULL,             -- absolute path under [database].backups_dir
  size_bytes INTEGER NOT NULL,
  created_by TEXT,                      -- creator's username at backup time (no FK)
  created_at INTEGER NOT NULL
);

CREATE TABLE app_settings (
  key        TEXT PRIMARY KEY,          -- dotted key path, e.g. 'auth.session_expiry_hours'
  value      TEXT NOT NULL,             -- JSON-encoded value (serde_json::Value)
  updated_at INTEGER NOT NULL           -- unix seconds
);

CREATE INDEX idx_jobs_claim
    ON jobs(priority DESC, available_at, created_at) WHERE status = 'queued';

CREATE INDEX idx_jobs_created ON jobs(created_at DESC, id DESC);

CREATE UNIQUE INDEX idx_jobs_dedupe_active
    ON jobs(dedupe_key)
    WHERE dedupe_key IS NOT NULL AND status IN ('queued', 'running');

CREATE INDEX idx_jobs_finished ON jobs(status, finished_at);

CREATE INDEX idx_jobs_kind_created ON jobs(kind, created_at DESC);

CREATE INDEX idx_jobs_owner ON jobs(owner_user_id, created_at DESC);

CREATE INDEX idx_jobs_status_created ON jobs(status, created_at DESC, id DESC);

CREATE INDEX idx_job_runs_job ON job_runs(job_id, started_at DESC);

CREATE INDEX idx_scheduled_tasks_due ON scheduled_tasks(enabled, next_run_at);

CREATE INDEX idx_scheduled_tasks_kind ON scheduled_tasks(kind);

CREATE UNIQUE INDEX idx_scheduled_tasks_kind_global
    ON scheduled_tasks(kind) WHERE subject IS NULL;

CREATE UNIQUE INDEX idx_scheduled_tasks_kind_subject
    ON scheduled_tasks(kind, subject) WHERE subject IS NOT NULL;

CREATE INDEX idx_task_runs_task ON task_runs(task_id, started_at DESC);
