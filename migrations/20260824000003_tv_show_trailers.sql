-- ADI-001 / ADR-067: first-class trailers for TV shows (Phase 3, item 9).
--
-- `media_item_trailers` is keyed by `media_items` (movies + episode files), so
-- it can't hold show-level trailers (a show is a `tv_shows` row, not a media
-- item). This table is the show-level twin, mirroring the same shape. Writing
-- still goes through the WriteActor (verify.sh grep guard).

CREATE TABLE IF NOT EXISTS tv_show_trailers (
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
