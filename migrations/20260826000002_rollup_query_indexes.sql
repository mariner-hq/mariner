-- Indexes for the show/season cast+crew+genre+company rollup read path.
--
-- The aggregation queries (find_aggregated_cast/crew_for_show|season,
-- find_genres_for_show|season, find_companies_for_show) filter media_items by
-- season_id against an IN-subquery over tv_seasons, then join back to the
-- media_item_* join tables. Without these, the planner scans the whole join
-- tables per detail-page load; the pair (season_id → media_item_id) turns the
-- rollup into a bounded point-lookup over one season's episodes, regardless of
-- library size. The media_item_id indexes also serve the batch IN-lists
-- (find_*_for_items_batch) used by listings.

CREATE INDEX IF NOT EXISTS idx_media_items_season_id ON media_items(season_id);
CREATE INDEX IF NOT EXISTS idx_media_item_cast_media_item_id ON media_item_cast(media_item_id);
CREATE INDEX IF NOT EXISTS idx_media_item_crew_media_item_id ON media_item_crew(media_item_id);
CREATE INDEX IF NOT EXISTS idx_media_item_genres_media_item_id ON media_item_genres(media_item_id);
CREATE INDEX IF NOT EXISTS idx_media_item_companies_media_item_id ON media_item_companies(media_item_id);
