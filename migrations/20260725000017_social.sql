-- Mariner 0.1.0 schema, entity `social`.
--
-- Outward-facing sharing and events: guest share tokens, webhook endpoints and
-- the activity feed.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * share_tokens
--   * webhook_configs
--   * activity_feed
--   * idx_share_tokens_created_by
--   * idx_webhook_configs_enabled
--   * idx_activity_feed_created_at
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE share_tokens (
    token       TEXT PRIMARY KEY NOT NULL,
    scope_type  TEXT NOT NULL CHECK (scope_type IN ('library', 'item', 'server')),
    library_id  TEXT REFERENCES libraries(id) ON DELETE RESTRICT,
    item_id     TEXT REFERENCES media_items(id) ON DELETE RESTRICT,
    created_by  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    expires_at  INTEGER,
    revoked_at  INTEGER,
    CHECK (
        (scope_type = 'library' AND library_id IS NOT NULL AND item_id IS NULL) OR
        (scope_type = 'item' AND item_id IS NOT NULL AND library_id IS NULL) OR
        (scope_type = 'server' AND library_id IS NULL AND item_id IS NULL)
    )
);

CREATE TABLE webhook_configs (
    id          TEXT PRIMARY KEY NOT NULL,
    url         TEXT NOT NULL,
    event_types TEXT NOT NULL,
    created_by  TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    created_at  INTEGER NOT NULL,
    enabled     INTEGER NOT NULL DEFAULT 1
);

CREATE TABLE activity_feed (
    id          TEXT PRIMARY KEY NOT NULL,
    event_name  TEXT NOT NULL,
    event_data  TEXT NOT NULL,   -- JSON blob of the serialized event
    created_at  INTEGER NOT NULL, -- unix seconds
    user_id     TEXT
);

CREATE INDEX idx_share_tokens_created_by ON share_tokens(created_by);

CREATE INDEX idx_webhook_configs_enabled ON webhook_configs(enabled);

CREATE INDEX idx_activity_feed_created_at ON activity_feed(created_at);
