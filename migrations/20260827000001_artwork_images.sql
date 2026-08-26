-- ADR-068: Artwork variants (backdrop) + local image cache (Phase 1).
--
-- Two art types per item (poster + backdrop; episodes keep their still) plus
-- variant/cache-state tables. The poster_url/backdrop_url columns are the
-- denormalized read fast-path (list DTOs never pay a group-join); the image
-- tables are the write target, the picker source, and the cache index. Cache
-- files are derived data at {images.cache_dir}/{owner_id}/{kind}; the row's
-- cached_at/cached_size/content_type describe the file.
-- All writes still go through the WriteActor (verify.sh grep guard).
--
-- Three tables, one row shape — exactly the ADR-067 trailer precedent: shows
-- and seasons are not media_items, so each owner kind gets its own table
-- keyed by its own id; only the owner key column differs.

-- Best-artwork columns (mirror the existing poster_url columns).
ALTER TABLE media_metadata ADD COLUMN backdrop_url TEXT;   -- movies (episodes keep still_url)
ALTER TABLE tv_shows       ADD COLUMN backdrop_url TEXT;
ALTER TABLE tv_seasons     ADD COLUMN backdrop_url TEXT;

-- All image variants + cache state. UNIQUE(owner_id, kind, url) makes
-- re-enrichment idempotent: the same URL is upserted, never duplicated.
CREATE TABLE IF NOT EXISTS media_item_images (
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
CREATE INDEX IF NOT EXISTS idx_media_item_images_media_item_id
    ON media_item_images(media_item_id);

CREATE TABLE IF NOT EXISTS tv_show_images (
    id            TEXT PRIMARY KEY,
    show_id       TEXT NOT NULL REFERENCES tv_shows(id) ON DELETE RESTRICT,
    kind          TEXT NOT NULL,
    provider      TEXT NOT NULL,
    url           TEXT NOT NULL,
    width         INTEGER,
    height        INTEGER,
    language      TEXT,
    score         REAL,
    sort          INTEGER,
    content_type  TEXT,
    cached_at     INTEGER,
    cached_size   INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    UNIQUE(show_id, kind, url)
);
CREATE INDEX IF NOT EXISTS idx_tv_show_images_show_id
    ON tv_show_images(show_id);

CREATE TABLE IF NOT EXISTS tv_season_images (
    id            TEXT PRIMARY KEY,
    season_id     TEXT NOT NULL REFERENCES tv_seasons(id) ON DELETE RESTRICT,
    kind          TEXT NOT NULL,
    provider      TEXT NOT NULL,
    url           TEXT NOT NULL,
    width         INTEGER,
    height        INTEGER,
    language      TEXT,
    score         REAL,
    sort          INTEGER,
    content_type  TEXT,
    cached_at     INTEGER,
    cached_size   INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    UNIQUE(season_id, kind, url)
);
CREATE INDEX IF NOT EXISTS idx_tv_season_images_season_id
    ON tv_season_images(season_id);
