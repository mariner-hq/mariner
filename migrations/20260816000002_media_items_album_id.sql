-- Index for album/artist music-browse lookups: `find_by_album_id_paginated`
-- and `count_by_album_id` filter on `media_items.album_id`,
-- `find_by_artist_id_paginated`/`count_by_artist_id` join through it, and
-- album tracks sort by `track_number`. Documented in the MAR-018 migration
-- notes but never actually created — without it every album and artist-tracks
-- request full-scans media_items. The composite covers the
-- `ORDER BY mi.track_number` as well. (ADR-009: re-benchmark the insert path
-- after adding — the read win dominates for music libraries.)
CREATE INDEX idx_media_items_album_id
    ON media_items(album_id, track_number);
