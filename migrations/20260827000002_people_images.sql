-- ADR-068: people headshots through the local image cache.
--
-- Cast/crew/people headshots are artwork too: previously the only image
-- class the proxy did not serve — `people.headshot_url` was hotlinked and
-- the strict CSP (img-src 'self') rendered it broken. This table gives
-- people the same variant-row shape as the three owner image tables
-- (media_item_images / tv_show_images / tv_season_images); only the owner
-- key column differs (`person_id`). One row per person headshot
-- (UNIQUE(person_id, kind, url)), cache state lives on the row, and the
-- file lands at {images.cache_dir}/{person_id}/headshot/{image_id} so
-- maintenance (LRU eviction, orphan sweep, self-healing) covers people
-- exactly like items/shows/seasons.
-- All writes still go through the WriteActor (verify.sh grep guard).
CREATE TABLE IF NOT EXISTS people_images (
    id            TEXT PRIMARY KEY,               -- uuid v7, app-generated (ADR-030)
    person_id     TEXT NOT NULL REFERENCES people(id) ON DELETE RESTRICT,
    kind          TEXT NOT NULL,                  -- 'headshot' today; future kinds allowed
    provider      TEXT NOT NULL,                  -- 'tmdb' | 'tvdb' | ...
    url           TEXT NOT NULL,                  -- origin URL (source of truth)
    width         INTEGER,
    height        INTEGER,
    language      TEXT,
    score         REAL,
    sort          INTEGER,
    content_type  TEXT,                           -- filled on first cache write
    cached_at     INTEGER,                        -- NULL until cached
    cached_size   INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    UNIQUE(person_id, kind, url)
);
CREATE INDEX IF NOT EXISTS idx_people_images_person_id
    ON people_images(person_id);
