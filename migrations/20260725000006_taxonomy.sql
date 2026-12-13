-- Mariner 0.1.0 schema, entity `taxonomy`.
--
-- Classification and curation: the genre vocabulary, user collections (with
-- their media-item and show memberships), the media-item/genre join, and
-- user-defined smart playlists.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * genres
--   * collections
--   * collection_items
--   * media_item_genres
--   * smart_playlists
--   * idx_collections_owner_user_id
--   * idx_collection_items_media_item_id
--   * idx_collection_items_show_id
--   * idx_media_item_genres_media_item_id
--   * idx_media_item_genres_genre_id
--   * idx_smart_playlists_owner_user_id
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE genres (
    id          TEXT PRIMARY KEY,
    name        TEXT    NOT NULL UNIQUE,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE collections (
    id              TEXT PRIMARY KEY,
    name            TEXT NOT NULL,
    owner_user_id   TEXT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

CREATE TABLE collection_items (
    id              TEXT PRIMARY KEY,
    collection_id   TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    media_item_id   TEXT REFERENCES media_items(id) ON DELETE CASCADE,
    show_id         TEXT REFERENCES tv_shows(id) ON DELETE CASCADE,
    created_at      INTEGER NOT NULL,
    -- Exactly one membership kind per row — never both, never neither.
    CHECK ((media_item_id IS NULL) != (show_id IS NULL)),
    UNIQUE(collection_id, media_item_id),
    UNIQUE(collection_id, show_id)
);

CREATE TABLE media_item_genres (
    id              TEXT PRIMARY KEY,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    genre_id        TEXT NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, genre_id)
);

CREATE TABLE smart_playlists (
    id              TEXT PRIMARY KEY,
    owner_user_id   TEXT NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name            TEXT NOT NULL,
    rules           TEXT NOT NULL CHECK (json_valid(rules)),
    sorts           TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

CREATE INDEX idx_collections_owner_user_id ON collections(owner_user_id);

CREATE INDEX idx_collection_items_media_item_id ON collection_items(media_item_id);

CREATE INDEX idx_collection_items_show_id ON collection_items(show_id);

CREATE INDEX idx_media_item_genres_media_item_id ON media_item_genres(media_item_id);

CREATE INDEX idx_media_item_genres_genre_id ON media_item_genres(genre_id);

CREATE INDEX idx_smart_playlists_owner_user_id
    ON smart_playlists(owner_user_id);
