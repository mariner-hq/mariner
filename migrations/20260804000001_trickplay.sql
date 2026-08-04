-- MAR-044: Trickplay scrubbing thumbnails — sprite sheet generation during
-- enrichment, served on demand for seek-bar previews.
--
-- One row per media item (1:1). The sprite sheet JPEG lives on disk under
-- the configured `[trickplay] cache_dir`; `sprite_path` records its location.
-- `manifest_json` is stored inline so the serve endpoint returns it without
-- a second filesystem read per request.
--
-- Design decisions:
--   * ON DELETE CASCADE on media_item_id — a deliberate exception to ADR-011's
--     RESTRICT-everywhere default, same pattern as technical_info (MAR-021)
--     and subtitles (MAR-030). Trickplay data is derived from a specific file;
--     if the file is deleted its sprite is meaningless.
--   * UNIQUE(media_item_id) enforces the 1:1 relationship. Re-generation
--     upserts into this row (ON CONFLICT ... DO UPDATE), never duplicates.
--   * `source_mtime` is the source file's mtime at generation time — used
--     by the freshness guard to skip re-generation for unchanged files,
--     same pattern as ProbeService (MAR-021).
--   * Generation runs during enrichment (MAR-024), NOT on-demand — a
--     deliberate divergence from the MAR-021/030 on-demand-then-cache
--     pattern, documented in MAR-044's design decisions.

CREATE TABLE IF NOT EXISTS trickplay_data (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id    INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    frame_count      INTEGER NOT NULL,
    interval_seconds INTEGER NOT NULL,
    thumb_width      INTEGER NOT NULL,
    thumb_height     INTEGER NOT NULL,
    tile_columns     INTEGER NOT NULL,
    tile_rows        INTEGER NOT NULL,
    sprite_path      TEXT NOT NULL,
    manifest_json    TEXT NOT NULL,
    source_mtime     INTEGER NOT NULL,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    UNIQUE(media_item_id)
);
