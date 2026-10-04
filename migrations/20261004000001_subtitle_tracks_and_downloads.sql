-- Subtitle tracks: SDH/title provenance, provider downloads, and cache lifecycle.
--
-- Rebuilds `subtitles` in place to add:
--   * `title`            — stream title tag (embedded) or provider release name.
--   * `hearing_impaired` — ffprobe `disposition.hearing_impaired` (SDH/CC).
--   * `provider` / `provider_file_id` — provenance for downloaded tracks.
--   * `source` gains 'downloaded' (a provider-fetched file cached on disk,
--     distinct from a co-located sidecar).
--
-- SQLite cannot ALTER a CHECK constraint, so the table is rebuilt. This is the
-- pre-alpha in-place migration window (founding premise; MAR-131 consolidates
-- history before 0.1.0).
--
-- `media_subtitle_tracks` is intentionally left in place for now: the
-- technical-info surface still reads it. Unifying the two tables is a
-- follow-up (see docs/plans/subtitles.md).

CREATE TABLE subtitles_new (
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

INSERT INTO subtitles_new
    (id, media_item_id, language, format, source, forced, is_default,
     hearing_impaired, track_index, file_path, converted_path, created_at, updated_at)
    SELECT id, media_item_id, language, format, source, forced, is_default,
           0, track_index, file_path, converted_path, created_at, updated_at
    FROM subtitles;

DROP TABLE subtitles;
ALTER TABLE subtitles_new RENAME TO subtitles;

-- One downloaded row per (item, provider, provider file); partial so the
-- external/embedded rows (NULL provider_file_id) are unaffected.
CREATE UNIQUE INDEX idx_subtitles_provider_file
    ON subtitles(media_item_id, provider, provider_file_id)
    WHERE provider_file_id IS NOT NULL;

-- Subtitle tracks are now unified in `subtitles`; the probe-only table is
-- gone. Embedded rows are written by the probe write path.
DROP TABLE IF EXISTS media_subtitle_tracks;
