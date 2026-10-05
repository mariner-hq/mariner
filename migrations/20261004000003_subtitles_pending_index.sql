-- Supporting index for the background pre-extraction work list
-- (`find_items_with_unconverted_embedded`): without it the query full-scans
-- the `subtitles` index on every convergence pass.
CREATE INDEX idx_subtitles_pending_embedded
    ON subtitles(source, converted_path, track_index);
