-- Mariner 0.1.0 schema, entity `subtitles`.
--
-- Embedded, external and downloaded subtitle tracks for a media item.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * subtitles
--   * idx_subtitles_pending_embedded
--   * idx_subtitles_provider_file
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE subtitles (
    id                TEXT PRIMARY KEY,
    media_item_id     TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    language          TEXT,
    title             TEXT,
    format            TEXT NOT NULL,
    source            TEXT NOT NULL CHECK (source IN ('embedded', 'external', 'downloaded')),
    forced            INTEGER NOT NULL DEFAULT 0,
    is_default        INTEGER NOT NULL DEFAULT 0,
    hearing_impaired  INTEGER NOT NULL DEFAULT 0,
    track_index       INTEGER,
    file_path         TEXT,
    converted_path    TEXT,
    provider          TEXT,
    provider_file_id  TEXT,
    created_at        INTEGER NOT NULL,
    updated_at        INTEGER NOT NULL,
    UNIQUE(media_item_id, source, track_index)
);

CREATE INDEX idx_subtitles_pending_embedded
    ON subtitles(source, converted_path, track_index);

CREATE UNIQUE INDEX idx_subtitles_provider_file
    ON subtitles(media_item_id, provider, provider_file_id)
    WHERE provider_file_id IS NOT NULL;
