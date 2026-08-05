-- MAR-048: activity feed — persisted record of recent domain events.
-- Retention enforced by the background prune task (30-day window, 10k-row cap).
CREATE TABLE activity_feed (
    id          TEXT PRIMARY KEY NOT NULL,
    event_name  TEXT NOT NULL,
    event_data  TEXT NOT NULL,   -- JSON blob of the serialized event
    created_at  INTEGER NOT NULL -- unix seconds
);

CREATE INDEX idx_activity_feed_created_at ON activity_feed(created_at);
