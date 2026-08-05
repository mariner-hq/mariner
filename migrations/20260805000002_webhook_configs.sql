-- MAR-048: admin-defined webhook destinations.
-- event_types is a JSON array of event-name strings, e.g. '["library.scanned"]'.
CREATE TABLE webhook_configs (
    id          TEXT PRIMARY KEY NOT NULL,
    url         TEXT NOT NULL,
    event_types TEXT NOT NULL,
    created_by  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1
);

CREATE INDEX idx_webhook_configs_enabled ON webhook_configs(enabled);
