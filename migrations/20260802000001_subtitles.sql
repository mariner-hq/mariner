-- MAR-030: Subtitle tracks — on-demand discovery, extraction, and WebVTT
-- conversion for browser playback.
--
-- One row per discoverable subtitle track for a media item:
--   * embedded streams probed from the container via ffprobe (source='embedded')
--   * co-located sidecar files (.srt/.ass/.vtt) matching the media filename
--     (source='external')
--
-- Design decisions:
--   * ON DELETE CASCADE on media_item_id — a deliberate exception to ADR-011's
--     RESTRICT-everywhere default, same pattern as the MAR-016/019/020/021
--     join-and-derived tables. A subtitle track is derived from a specific
--     file; if the file is deleted its track rows are meaningless.
--   * Discovery is on-demand (first GET /items/{id}/subtitles), never during
--     scanning (MAR-004/005) or enrichment (MAR-024) — keeps the scan-speed
--     benchmark meaningful, and most tracks are never requested. Rows persist
--     here, so discovery runs once per item.
--   * `format` is the normalized format name ("srt" | "ass" | "vtt") or the
--     raw codec for formats we cannot convert to WebVTT (e.g.
--     "hdmv_pgs_subtitle" bitmap subs). Only text formats are servable.
--   * `track_index` is the ffprobe stream index for embedded tracks (NULL for
--     external). UNIQUE(media_item_id, source, track_index) dedupes embedded
--     tracks on re-discovery via INSERT OR IGNORE; external rows carry NULL
--     track_index, and SQLite treats NULLs as distinct in UNIQUE indexes, so
--     the constraint never accidentally dedupes sidecars.
--   * `file_path` is the extraction/original location: the sidecar path
--     itself for external tracks; the extracted standalone file for embedded
--     tracks once extracted (NULL until then — extraction happens on the
--     first serve request).
--   * `converted_path` is the WebVTT cache file once converted (NULL until
--     then; native-VTT tracks never set it — their file_path is already
--     servable).
--   * `language` is the ISO 639 code from the container stream tags or the
--     sidecar's language suffix, lowercased; NULL when the suffix is not a
--     recognized code (best-effort parsing — see the MAR-030 design decision
--     in .agents/tasks.md).
--   * `forced`/`is_default` come from the ffprobe disposition for embedded
--     tracks; sidecars default to 0/0.
--   * No explicit index on media_item_id — the UNIQUE(media_item_id, source,
--     track_index) index already has media_item_id as its leftmost column
--     (index discipline, 2026-07-30).

CREATE TABLE IF NOT EXISTS subtitles (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    language        TEXT,
    format          TEXT NOT NULL,
    source          TEXT NOT NULL CHECK (source IN ('embedded', 'external')),
    forced          INTEGER NOT NULL DEFAULT 0,
    is_default      INTEGER NOT NULL DEFAULT 0,
    track_index     INTEGER,
    file_path       TEXT,
    converted_path  TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, source, track_index)
);
