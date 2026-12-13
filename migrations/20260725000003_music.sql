-- Mariner 0.1.0 schema, entity `music`.
--
-- Music artists and albums. Albums are the join target for music library
-- media items (`media_items.album_id`); they carry no library FK of their own.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * artists
--   * albums
--   * idx_artists_name_lower
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE artists (
    id          TEXT PRIMARY KEY,
    name        TEXT    NOT NULL UNIQUE,
    provider_id TEXT,
    provider    TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE albums (
    id          TEXT PRIMARY KEY,
    artist_id   TEXT NOT NULL REFERENCES artists(id) ON DELETE RESTRICT,
    title       TEXT    NOT NULL,
    year        INTEGER,
    provider_id TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    UNIQUE(artist_id, title)
);

CREATE INDEX idx_artists_name_lower ON artists(LOWER(name));
