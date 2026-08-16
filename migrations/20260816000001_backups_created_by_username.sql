-- Backups: created_by now stores the creator's *username* (display-only,
-- historical), not the user id. The old FK to users(id) no longer applies —
-- a deleted user must not block backup rows, and the name stays as recorded.
-- SQLite cannot alter constraints, so the table is rebuilt without the FK.
CREATE TABLE backups_new (
  id         TEXT PRIMARY KEY,          -- UUID v7 (ADR-030)
  file_path  TEXT NOT NULL,             -- absolute path under [database].backups_dir
  size_bytes INTEGER NOT NULL,
  created_by TEXT,                      -- creator's username at backup time (no FK)
  created_at INTEGER NOT NULL
);

INSERT INTO backups_new (id, file_path, size_bytes, created_by, created_at)
  SELECT id, file_path, size_bytes, created_by, created_at FROM backups;

DROP TABLE backups;
ALTER TABLE backups_new RENAME TO backups;
