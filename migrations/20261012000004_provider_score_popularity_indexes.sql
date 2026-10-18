-- Index the attention aggregate alongside the quality aggregate (ADR-080).
--
-- `mariner_popularity` is a browse sort key (`SortField::MarinerPopularity`),
-- so it needs the same index as `mariner_score`. Additive; no data change.

CREATE INDEX IF NOT EXISTS idx_media_metadata_mariner_popularity
    ON media_metadata(mariner_popularity);
CREATE INDEX IF NOT EXISTS idx_tv_shows_mariner_popularity
    ON tv_shows(mariner_popularity);
