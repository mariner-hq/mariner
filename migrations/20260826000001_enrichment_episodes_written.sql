-- D7 follow-up: persist the show-first (TV) enrichment signal.
--
-- A TV library's run enqueues one Show task per show and zero episode Item
-- tasks, so `enrichment_done/total/failed` stay 0 and the run's real output
-- (`episodes_written`) was only visible live via SSE. Persisting it lets the
-- UI show "N episodes written" in the completed state, same as the item
-- counters for movie libraries.
ALTER TABLE libraries ADD COLUMN enrichment_episodes_written INTEGER NOT NULL DEFAULT 0;

-- Backfill for libraries that already completed a run before this migration:
-- the number of episodes that currently have a metadata row is the best
-- approximation of what the last run wrote. Guarded to completed runs only.
UPDATE libraries
SET enrichment_episodes_written = (
    SELECT COUNT(*)
    FROM media_metadata mm
    JOIN media_items mi ON mi.id = mm.media_item_id
    WHERE mi.season_id IS NOT NULL AND mi.library_id = libraries.id
)
WHERE enrichment_status = 'done' AND enrichment_episodes_written = 0;
