-- Mariner 0.1.0 schema, entity `markers`.
--
-- Skip markers (chapters, intro, credits) for a media item and the per-season
-- bookkeeping row for intro/credits detection runs.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * media_markers
--   * marker_analysis
--   * idx_media_markers_item_kind_source_start
--   * idx_marker_analysis_season_id
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE media_markers (
    id                     TEXT PRIMARY KEY NOT NULL,
    media_item_id          TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    kind                   TEXT NOT NULL CHECK (kind IN ('chapter', 'intro', 'credits')),
    start_seconds          REAL NOT NULL CHECK (start_seconds >= 0),
    end_seconds            REAL CHECK (end_seconds IS NULL
                                       OR end_seconds > start_seconds),
    -- Skip markers are intervals: an intro/credits without an end has no
    -- skip target (D-4). Chapters may be point markers.
    source                 TEXT NOT NULL CHECK (source IN ('embedded', 'detection', 'manual')),
    confidence             REAL CHECK (confidence IS NULL OR (confidence >= 0.0 AND confidence <= 1.0)),
    -- Provenance for classified embedded chapters (D-3).
    derived_from_chapter_id TEXT REFERENCES media_markers(id) ON DELETE CASCADE,
    created_at             INTEGER NOT NULL,
    updated_at             INTEGER NOT NULL,
    detection_method       TEXT
        CHECK (detection_method IS NULL OR detection_method IN ('audio', 'structural', 'fused')),
    title                  TEXT
);

CREATE TABLE marker_analysis (
    show_id            TEXT NOT NULL REFERENCES tv_shows(id) ON DELETE CASCADE,
    season_id          TEXT NOT NULL REFERENCES tv_seasons(id) ON DELETE CASCADE,
    status             TEXT NOT NULL CHECK (status IN ('pending', 'completed', 'failed')),
    episode_set_hash   TEXT NOT NULL,
    episode_count      INTEGER NOT NULL,
    algorithm_version  INTEGER NOT NULL,
    intro_found        INTEGER,
    credits_found      INTEGER,
    last_error         TEXT,
    attempt_count      INTEGER NOT NULL DEFAULT 0,
    analyzed_at        INTEGER,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL,
    PRIMARY KEY (show_id, season_id)
);

CREATE UNIQUE INDEX idx_media_markers_item_kind_source_start
    ON media_markers(media_item_id, kind, source, start_seconds);

CREATE INDEX idx_marker_analysis_season_id ON marker_analysis(season_id);
