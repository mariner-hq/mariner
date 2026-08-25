-- ADI-001 / ADR-067: first-class trailers for TV seasons (seasons are
-- first-class citizens, not second-class).
--
-- `tv_show_trailers` is keyed by `tv_shows`; season trailers belong to
-- `tv_seasons`. Same shape, same write rules (WriteActor only, verify.sh
-- guard). Source: TVDb `SeasonExtendedRecord.trailers`, TMDb
-- `tv/{id}/season/{n}?append_to_response=videos`.

CREATE TABLE IF NOT EXISTS tv_season_trailers (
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
