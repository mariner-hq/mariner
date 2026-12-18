-- Mariner events sidecar schema baseline.
--
-- The events database is disposable: pre-ledger events.db files are rejected
-- at boot and must be deleted rather than upgraded. Fresh files start here.
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/events-applied.schema.

CREATE TABLE activity_feed (
    id          TEXT PRIMARY KEY NOT NULL,
    event_name  TEXT NOT NULL,
    event_data  TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    user_id     TEXT
);

CREATE INDEX idx_activity_feed_created_at ON activity_feed(created_at);
