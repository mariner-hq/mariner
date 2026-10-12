-- Generic scheduled tasks (MAR-067). One row per background task; `kind`
-- selects the executor, `subject` is an optional scope ref (e.g. a library id)
-- and `schedule` is a typed JSON recurrence. Replaces the scan-only
-- `scan_schedules` table (no backfill — pre-alpha, dev DBs are recreated).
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

-- One task per (kind, subject); global tasks (NULL subject) are unique by kind.
CREATE UNIQUE INDEX idx_scheduled_tasks_kind_subject
    ON scheduled_tasks(kind, subject) WHERE subject IS NOT NULL;
CREATE UNIQUE INDEX idx_scheduled_tasks_kind_global
    ON scheduled_tasks(kind) WHERE subject IS NULL;
CREATE INDEX idx_scheduled_tasks_due ON scheduled_tasks(enabled, next_run_at);

-- Bounded run history (newest N per task, pruned by the scheduler).
CREATE TABLE task_runs (
    id          TEXT PRIMARY KEY NOT NULL,
    task_id     TEXT NOT NULL REFERENCES scheduled_tasks(id) ON DELETE CASCADE,
    started_at  INTEGER NOT NULL,
    finished_at INTEGER,
    status      TEXT NOT NULL,
    summary     TEXT,
    error       TEXT
);
CREATE INDEX idx_task_runs_task ON task_runs(task_id, started_at DESC);

DROP TABLE scan_schedules;
