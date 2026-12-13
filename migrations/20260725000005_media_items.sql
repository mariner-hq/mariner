-- Mariner 0.1.0 schema, entity `media_items`.
--
-- The file-level catalog row for every movie, episode and track, plus its
-- artwork and trailer rows. Metadata and probe output live in their own
-- entities (`media_metadata`, `media_technical`).
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * media_items
--   * media_item_images
--   * media_item_trailers
--   * idx_media_items_browse
--   * idx_media_items_missing_since
--   * idx_media_items_season_id
--   * idx_media_items_season_episode
--   * idx_media_items_album_id
--   * idx_media_item_images_media_item_id
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE media_items (
    id          TEXT PRIMARY KEY,
    library_id  TEXT NOT NULL REFERENCES libraries(id) ON DELETE RESTRICT,
    path        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    mtime       INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    missing_since INTEGER,
    season_id   TEXT REFERENCES tv_seasons(id) ON DELETE RESTRICT,
    episode_number INTEGER,
    album_id    TEXT REFERENCES albums(id) ON DELETE RESTRICT,
    track_number INTEGER,
    UNIQUE(library_id, path)
);

CREATE TABLE media_item_images (
    id            TEXT PRIMARY KEY,               -- uuid v7, app-generated (ADR-030)
    media_item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE RESTRICT,
    kind          TEXT NOT NULL,                  -- 'poster' | 'backdrop' | 'still' | ...
    provider      TEXT NOT NULL,                  -- 'tmdb' | 'tvdb' | 'nfo' | ...
    url           TEXT NOT NULL,                  -- origin URL (source of truth)
    width         INTEGER,                        -- when the provider reports it
    height        INTEGER,
    language      TEXT,
    score         REAL,                           -- provider artwork score (TVDb)
    sort          INTEGER,                        -- display order within kind
    content_type  TEXT,                           -- filled on first cache write
    cached_at     INTEGER,                        -- NULL until cached
    cached_size   INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    UNIQUE(media_item_id, kind, url)
);

CREATE TABLE media_item_trailers (
    id              TEXT PRIMARY KEY,               -- uuid v7, app-generated (ADR-030)
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE RESTRICT,
    provider        TEXT NOT NULL,                  -- 'tvdb' | 'tmdb'
    provider_key    TEXT NOT NULL,                  -- TVDb trailer id / TMDb video id
    name            TEXT,
    url             TEXT,                           -- resolved YouTube/Vimeo URL from key+site
    site            TEXT,                           -- 'YouTube' | 'Vimeo' | ...
    kind            TEXT,                           -- 'Trailer' | 'Clip' | 'Behind the Scenes' | ...
    is_official     INTEGER,                        -- 0/1
    language        TEXT,
    published_at    INTEGER,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, provider, provider_key)
);

CREATE INDEX idx_media_items_browse
    ON media_items(library_id, created_at);

CREATE INDEX idx_media_items_missing_since ON media_items(missing_since);

CREATE INDEX idx_media_items_season_id ON media_items(season_id);

CREATE UNIQUE INDEX idx_media_items_season_episode
    ON media_items(season_id, episode_number)
    WHERE season_id IS NOT NULL;

CREATE INDEX idx_media_items_album_id
    ON media_items(album_id, track_number);

CREATE INDEX idx_media_item_images_media_item_id
    ON media_item_images(media_item_id);
