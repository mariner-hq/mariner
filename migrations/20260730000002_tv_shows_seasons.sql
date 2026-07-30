-- TV show/season/episode data model (MAR-017).
--
-- Design notes:
--   * tv_shows and tv_seasons are additive — they don't replace media_items.
--     An episode IS a media_item with season_id + episode_number populated.
--     Movies/music items keep season_id = NULL and are unaffected.
--   * All FK constraints use ON DELETE RESTRICT (ADR-011) — no silent cascading.
--   * UNIQUE(show_id, season_number) on tv_seasons prevents duplicate season
--     numbers within a show.
--   * A partial unique index on media_items(season_id, episode_number) ensures
--     no two files claim the same episode slot within a season.
--   * All timestamps are Unix epoch seconds stored as INTEGER.
--   * provider_id / provider are nullable — populated by the enrichment pipeline
--     (MAR-024), not by the scanner.

CREATE TABLE IF NOT EXISTS tv_shows (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id  INTEGER NOT NULL REFERENCES libraries(id) ON DELETE RESTRICT,
    title       TEXT NOT NULL,
    provider_id TEXT,
    provider    TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_tv_shows_library_id ON tv_shows(library_id);

CREATE TABLE IF NOT EXISTS tv_seasons (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    show_id       INTEGER NOT NULL REFERENCES tv_shows(id) ON DELETE RESTRICT,
    season_number INTEGER NOT NULL,
    provider_id   TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    UNIQUE(show_id, season_number)
);

CREATE INDEX IF NOT EXISTS idx_tv_seasons_show_id ON tv_seasons(show_id);

-- Add TV linking columns to media_items (NULL for movies/music).
ALTER TABLE media_items ADD COLUMN season_id    INTEGER REFERENCES tv_seasons(id) ON DELETE RESTRICT;
ALTER TABLE media_items ADD COLUMN episode_number INTEGER;

-- Schema-level guard: no two files claim the same episode slot within a season.
-- Uses a partial index so NULL season_id rows (movies/music) are not checked.
-- This also serves as the lookup index for WHERE season_id = ? queries —
-- no separate idx_media_items_season_id is needed.
CREATE UNIQUE INDEX IF NOT EXISTS idx_media_items_season_episode
    ON media_items(season_id, episode_number)
    WHERE season_id IS NOT NULL;
