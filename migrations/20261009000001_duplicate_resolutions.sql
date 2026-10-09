-- Duplicate-review resolutions (ADR-077): a group an admin has acknowledged or
-- resolved never returns to the duplicate queue. `group_key` is the canonical
-- identity of the detected group (identity:<provider>:<provider_id> or
-- size:<size>:<duration>). Removing members deletes their DB rows only; the
-- files on disk are untouched.
CREATE TABLE duplicate_resolutions (
    id          TEXT PRIMARY KEY,
    group_key   TEXT NOT NULL UNIQUE,
    action      TEXT NOT NULL CHECK (action IN ('acknowledge', 'remove')),
    resolved_by TEXT,
    resolved_at INTEGER NOT NULL
);
