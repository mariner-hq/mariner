-- Scan pipeline status (docs/plans/scan-pipeline-status.md)
--
-- The server becomes the source of truth for background-pipeline state.
-- Each pool (enrichment / probe) persists its lifecycle status plus final
-- counters, written at enqueue ('running') and at pool completion ('done').
-- The counters stay item-only — show tasks are accounted in-memory via the
-- pool's pending_shows counter so they gate completion without polluting
-- the item counts the UI displays.
ALTER TABLE libraries ADD COLUMN enrichment_status TEXT NOT NULL DEFAULT 'idle';
ALTER TABLE libraries ADD COLUMN enrichment_done INTEGER NOT NULL DEFAULT 0;
ALTER TABLE libraries ADD COLUMN enrichment_total INTEGER NOT NULL DEFAULT 0;
ALTER TABLE libraries ADD COLUMN enrichment_failed INTEGER NOT NULL DEFAULT 0;
ALTER TABLE libraries ADD COLUMN probe_status TEXT NOT NULL DEFAULT 'idle';
ALTER TABLE libraries ADD COLUMN probe_done INTEGER NOT NULL DEFAULT 0;
ALTER TABLE libraries ADD COLUMN probe_total INTEGER NOT NULL DEFAULT 0;
ALTER TABLE libraries ADD COLUMN probe_failed INTEGER NOT NULL DEFAULT 0;
