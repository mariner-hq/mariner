-- Mariner 0.1.0 schema, entity `tv`.
--
-- TV shows, their seasons, and the artwork/trailer rows that belong to each.
-- Episodes are media items (`media_items.season_id`), not rows here.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * tv_shows
--   * tv_seasons
--   * tv_show_images
--   * tv_show_trailers
--   * tv_season_images
--   * tv_season_trailers
--   * idx_tv_shows_library_id
--   * idx_tv_shows_browse
--   * idx_tv_shows_title_lower_lib
--   * idx_tv_shows_mariner_score
--   * idx_tv_shows_mariner_popularity
--   * idx_tv_show_images_show_id
--   * idx_tv_season_images_season_id
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE tv_shows (
    id          TEXT PRIMARY KEY,
    library_id  TEXT NOT NULL REFERENCES libraries(id) ON DELETE RESTRICT,
    title       TEXT NOT NULL,
    provider_id TEXT,
    provider    TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    poster_url  TEXT,
    overview    TEXT,
    year        INTEGER,
    content_rating TEXT,
    status      TEXT,
    original_language TEXT,
    original_country  TEXT,
    first_aired INTEGER,
    last_aired  INTEGER,
    next_aired  INTEGER,
    average_runtime INTEGER,
    slug        TEXT,
    score       REAL,
    original_network TEXT,
    backdrop_url TEXT,
    mariner_score REAL,
    mariner_popularity REAL
);

CREATE TABLE tv_seasons (
    id            TEXT PRIMARY KEY,
    show_id       TEXT NOT NULL REFERENCES tv_shows(id) ON DELETE RESTRICT,
    season_number INTEGER NOT NULL,
    provider_id   TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    poster_url    TEXT,
    overview      TEXT,
    name          TEXT,
    year          INTEGER,
    air_date      INTEGER,
    image_url     TEXT,
    backdrop_url  TEXT,
    UNIQUE(show_id, season_number)
);

CREATE TABLE tv_show_images (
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

CREATE TABLE tv_show_trailers (
    id              TEXT PRIMARY KEY,               -- uuid v7, app-generated (ADR-030)
    show_id         TEXT NOT NULL REFERENCES tv_shows(id) ON DELETE RESTRICT,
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
    UNIQUE(show_id, provider, provider_key)
);

CREATE TABLE tv_season_images (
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

CREATE TABLE tv_season_trailers (
    id              TEXT PRIMARY KEY,               -- uuid v7, app-generated (ADR-030)
    season_id       TEXT NOT NULL REFERENCES tv_seasons(id) ON DELETE RESTRICT,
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
    UNIQUE(season_id, provider, provider_key)
);

CREATE INDEX idx_tv_shows_library_id ON tv_shows(library_id);

CREATE INDEX idx_tv_shows_browse
    ON tv_shows(library_id, created_at);

CREATE INDEX idx_tv_shows_title_lower_lib ON tv_shows(LOWER(title), library_id);

CREATE INDEX idx_tv_shows_mariner_score
    ON tv_shows(mariner_score);

CREATE INDEX idx_tv_shows_mariner_popularity
    ON tv_shows(mariner_popularity);

CREATE INDEX idx_tv_show_images_show_id
    ON tv_show_images(show_id);

CREATE INDEX idx_tv_season_images_season_id
    ON tv_season_images(season_id);
