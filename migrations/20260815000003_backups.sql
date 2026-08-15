-- Database backups (admin Backups page).
-- One row per backup file. created_by is deliberately SET NULL on user
-- deletion (ADR-011 exception): a backup row must never block deleting a
-- user. Filenames are server-constructed — no user input.
CREATE TABLE backups (
  id         TEXT PRIMARY KEY,          -- UUID v7 (ADR-030)
  file_path  TEXT NOT NULL,             -- absolute path under [database].backups_dir
  size_bytes INTEGER NOT NULL,
  created_by TEXT REFERENCES users(id) ON DELETE SET NULL,
  created_at INTEGER NOT NULL
);
