-- Duplicate-review resolutions: a group an admin has acknowledged or resolved
-- never returns to the duplicate queue. `group_key` is the canonical identity
-- of the detected group (identity:<provider>:<provider_id> or
-- size:<size>:<duration>). Removing members deletes their DB rows only; the
-- files on disk are untouched.
--
-- Retention: bounded by distinct detected group keys (one row per group via the
-- UNIQUE group_key upsert), so the table is self-limiting; no time window needed.
CREATE TABLE duplicate_resolutions (
    id          TEXT PRIMARY KEY,
    group_key   TEXT NOT NULL UNIQUE,
    action      TEXT NOT NULL CHECK (action IN ('acknowledge', 'remove')),
    resolved_by TEXT,
    resolved_at INTEGER NOT NULL
);
