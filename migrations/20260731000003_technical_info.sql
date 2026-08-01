-- MAR-021: Probed technical/stream metadata
--
-- One summary row per media item (1:1) plus one row per audio/subtitle
-- track — stored relationally, not as JSON blobs, so queries like "find
-- all items with an English subtitle track" work without deserializing.
--
-- Design decisions:
--   * All three tables use ON DELETE CASCADE on media_item_id — a deliberate
--     exception to ADR-011's RESTRICT-everywhere default, same pattern as the
--     MAR-016/019/020 join tables. Technical info is derived data: a probe of
--     a specific file. If the file is deleted, its probe results are
--     meaningless, so cascading them away loses nothing worth preserving.
--   * UNIQUE(media_item_id) on media_technical_info enforces the 1:1
--     relationship. Re-probing upserts into this row (ON CONFLICT ...
--     DO UPDATE) and replaces the track rows — no duplicate rows on re-probe.
--   * UNIQUE(media_item_id, track_index) on both track tables prevents
--     duplicate track rows for the same file.
--   * Summary columns (container, video_codec, audio_codec, resolution_*,
--     duration_seconds) are the file-level picture: primary video/audio
--     stream codec and resolution, format-level container and duration.
--     All nullable — a music file has no video stream, a video may have no
--     audio stream, and ffprobe can legitimately omit fields.
--     duration_seconds is REAL (fractional seconds); whole-second rounding
--     would lose precision for playback/seek math.
--   * Track rows keep ffprobe's stream index as track_index (unique per
--     file) and language comes from the stream's tags; both nullable because
--     ffprobe may not report them.
--   * No explicit index on media_item_id in the track tables — the
--     UNIQUE(media_item_id, track_index) index already has media_item_id as
--     its leftmost column (index discipline, 2026-07-30).
--   * Probing is never inline during scanning (MAR-004/005) — it runs as a
--     batched step of MAR-024's enrichment pipeline. See the MAR-021 design
--     decision in .agents/tasks.md.

CREATE TABLE IF NOT EXISTS media_technical_info (
    id                 INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id      INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    container          TEXT,
    video_codec        TEXT,
    audio_codec        TEXT,
    resolution_width   INTEGER,
    resolution_height  INTEGER,
    duration_seconds   REAL,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL,
    UNIQUE(media_item_id)
);

CREATE TABLE IF NOT EXISTS media_audio_tracks (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    track_index     INTEGER NOT NULL,
    codec           TEXT,
    language        TEXT,
    channels        INTEGER,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, track_index)
);

CREATE TABLE IF NOT EXISTS media_subtitle_tracks (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    track_index     INTEGER NOT NULL,
    codec           TEXT,
    language        TEXT,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, track_index)
);
