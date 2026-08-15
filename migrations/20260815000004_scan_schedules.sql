-- Per-library scan schedules (admin Scan page).
-- One schedule per library (UNIQUE(library_id)) — the repo upsert conflicts
-- on it. A schedule is meaningless without its library, so the FK CASCADEs
-- (join-row exception to the RESTRICT rule).
CREATE TABLE scan_schedules (
  id               TEXT PRIMARY KEY,
  library_id       TEXT NOT NULL REFERENCES libraries(id) ON DELETE CASCADE,
  enabled          INTEGER NOT NULL DEFAULT 1,
  interval_minutes INTEGER NOT NULL CHECK (interval_minutes >= 15),
  next_run_at      INTEGER,             -- unix seconds; null = needs first computation
  last_run_at      INTEGER,
  created_at       INTEGER NOT NULL,
  updated_at       INTEGER NOT NULL,
  UNIQUE(library_id)
);
