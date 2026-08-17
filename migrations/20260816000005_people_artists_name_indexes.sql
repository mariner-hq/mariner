-- Lookup indexes for the enrichment write path (2026-08-16): the actor's
-- write_cast/write_crew batch resolves people by `name IN (...)` with no
-- supporting index (full scan of `people` per item on large libraries), and
-- the artist lookup uses `LOWER(name) = LOWER(?)` which defeats the
-- `UNIQUE(name)` index entirely. Both are hot during enrichment of large
-- libraries (100k+ people).
CREATE INDEX idx_people_name ON people(name);
CREATE INDEX idx_artists_name_lower ON artists(LOWER(name));
