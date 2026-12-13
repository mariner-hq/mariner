-- Mariner 0.1.0 schema, entity `playback`.
--
-- Per-user watch progress and favorites.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * playback_state
--   * user_favorites
--   * idx_playback_state_media_item_id
--   * idx_playback_state_user_completed
--   * idx_user_favorites_media_item_id
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE playback_state (
    id               TEXT PRIMARY KEY,
    user_id          TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_item_id    TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position_seconds REAL NOT NULL,
    duration_seconds REAL NOT NULL,
    completed        INTEGER NOT NULL DEFAULT 0,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    play_count       INTEGER NOT NULL DEFAULT 0,
    UNIQUE(user_id, media_item_id)
);

CREATE TABLE user_favorites (
    id              TEXT PRIMARY KEY,
    user_id         TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    created_at      INTEGER NOT NULL,
    UNIQUE(user_id, media_item_id)
);

CREATE INDEX idx_playback_state_media_item_id ON playback_state(media_item_id);

CREATE INDEX idx_playback_state_user_completed ON playback_state(user_id, completed);

CREATE INDEX idx_user_favorites_media_item_id ON user_favorites(media_item_id);
