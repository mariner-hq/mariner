-- Per-item probe verdict: the last attempt's state, error, attempt budget, and
-- the source version it applied to.
--
-- Row absence means pending. A failed row is terminal for the recorded
-- source_mtime/source_size/probe_version; an ok row certifies the technical row
-- written in the same transaction.

CREATE TABLE media_probe_state (
    media_item_id  TEXT PRIMARY KEY REFERENCES media_items(id) ON DELETE CASCADE,
    state          TEXT NOT NULL CHECK (state IN ('ok', 'failed')),
    last_error     TEXT,
    attempt_count  INTEGER NOT NULL DEFAULT 0,
    source_mtime   INTEGER NOT NULL,
    source_size    INTEGER NOT NULL,
    probe_version  INTEGER NOT NULL,
    checked_at     INTEGER NOT NULL,
    created_at     INTEGER NOT NULL,
    updated_at     INTEGER NOT NULL
);
