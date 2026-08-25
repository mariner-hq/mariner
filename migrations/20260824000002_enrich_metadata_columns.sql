-- ADI-001 / ADR-067: extended metadata + first-class trailers (Phase 3).
--
-- Adds the columns/tables that let the enriched `ProviderMetadata` (Phase 1)
-- actually persist. Movies and episodes share `media_metadata`, so movie-only
-- and episode-only columns coexist there, all NULLABLE so NFO-only rows keep
-- working. Writing still goes through the WriteActor (verify.sh grep guard).

-- Show-level extras.
ALTER TABLE tv_shows ADD COLUMN status TEXT;
ALTER TABLE tv_shows ADD COLUMN original_language TEXT;
ALTER TABLE tv_shows ADD COLUMN original_country TEXT;
ALTER TABLE tv_shows ADD COLUMN first_aired INTEGER;
ALTER TABLE tv_shows ADD COLUMN last_aired INTEGER;
ALTER TABLE tv_shows ADD COLUMN next_aired INTEGER;
ALTER TABLE tv_shows ADD COLUMN average_runtime INTEGER;
ALTER TABLE tv_shows ADD COLUMN slug TEXT;
ALTER TABLE tv_shows ADD COLUMN score REAL;
ALTER TABLE tv_shows ADD COLUMN original_network TEXT;

-- Season extras.
ALTER TABLE tv_seasons ADD COLUMN year INTEGER;
ALTER TABLE tv_seasons ADD COLUMN air_date INTEGER;
ALTER TABLE tv_seasons ADD COLUMN image_url TEXT;

-- Movie + episode extras (shared `media_metadata` table).
-- `vote_average`/`vote_count` and `provider_id`/`release_date` already exist
-- (20260726000002) — only the genuinely new columns are added here.
ALTER TABLE media_metadata ADD COLUMN air_date INTEGER;        -- episode air date / movie release (ISO->epoch handled by write)
ALTER TABLE media_metadata ADD COLUMN still_url TEXT;           -- episode still / (movie backdrop later)
ALTER TABLE media_metadata ADD COLUMN tagline TEXT;             -- movie
ALTER TABLE media_metadata ADD COLUMN budget INTEGER;           -- movie
ALTER TABLE media_metadata ADD COLUMN revenue INTEGER;          -- movie
ALTER TABLE media_metadata ADD COLUMN status TEXT;              -- movie/show
ALTER TABLE media_metadata ADD COLUMN original_language TEXT;
ALTER TABLE media_metadata ADD COLUMN original_country TEXT;
ALTER TABLE media_metadata ADD COLUMN absolute_number INTEGER;  -- episode
ALTER TABLE media_metadata ADD COLUMN finale_type TEXT;         -- episode
ALTER TABLE media_metadata ADD COLUMN production_code TEXT;     -- episode
ALTER TABLE media_metadata ADD COLUMN episode_type TEXT;        -- episode

-- First-class, multi-value trailer/video links (movies and shows; episodes too
-- when a provider supplies them). Trailers are an array, so they get a real
-- table rather than a comma-joined column.
CREATE TABLE IF NOT EXISTS media_item_trailers (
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
