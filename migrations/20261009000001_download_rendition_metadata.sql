-- MAR-046: record the requested download rendition.
--
-- A download now selects a quality tier from the shared HLS ladder and may
-- burn a subtitle track into the video. Both are recorded so the downloads UI
-- can report what was produced (and re-request the same shape later).
--
-- Additive columns: nullable, so existing rows and the no-selection request
-- stay valid. The source of truth for playback is still `file_path`.
--
-- `subtitle_track_id` deliberately has NO foreign key: it is provenance for a
-- rendered artifact, and the referenced track may legitimately be re-discovered
-- or removed independently of the cached file. A FK would either block track
-- deletion (RESTRICT) or silently null the provenance (SET NULL). Recorded as
-- a deliberate exception to ADR-074.

ALTER TABLE downloads ADD COLUMN tier_name TEXT;
ALTER TABLE downloads ADD COLUMN subtitle_track_id TEXT;
