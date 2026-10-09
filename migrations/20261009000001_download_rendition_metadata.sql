-- MAR-046: record the requested download rendition.
--
-- A download now selects a quality tier from the shared HLS ladder and may
-- burn a subtitle track into the video. Both are recorded so the downloads UI
-- can report what was produced (and re-request the same shape later).
--
-- Additive columns: nullable, so existing rows and the no-selection request
-- stay valid. The source of truth for playback is still `file_path`.

ALTER TABLE downloads ADD COLUMN tier_name TEXT;
ALTER TABLE downloads ADD COLUMN subtitle_track_id TEXT;

-- Reverse lookup for the "is this item downloaded with a given track" UI query.
CREATE INDEX IF NOT EXISTS idx_downloads_media_item_tier
    ON downloads(media_item_id, tier_name);
