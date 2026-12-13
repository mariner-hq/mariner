-- Mariner 0.1.0 schema, entity `media_technical`.
--
-- Probe output for a media item: the single-row technical summary and its
-- per-track audio streams.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * media_technical_info
--   * media_audio_tracks
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE media_technical_info (
    id                 TEXT PRIMARY KEY,
    media_item_id      TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    container          TEXT,
    video_codec        TEXT,
    audio_codec        TEXT,
    resolution_width   INTEGER,
    resolution_height  INTEGER,
    duration_seconds   REAL,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL,
    video_profile      TEXT,
    video_pix_fmt      TEXT,
    color_transfer     TEXT,
    color_primaries    TEXT,
    audio_channels     INTEGER,
    audio_sample_rate  INTEGER,
    video_frame_rate   REAL,
    UNIQUE(media_item_id)
);

CREATE TABLE media_audio_tracks (
    id              TEXT PRIMARY KEY,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    track_index     INTEGER NOT NULL,
    codec           TEXT,
    language        TEXT,
    channels        INTEGER,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, track_index)
);
