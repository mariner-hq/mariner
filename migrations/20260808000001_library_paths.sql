-- MAR-101: library on-ramp — root path, last completed scan, live scan status.
--
-- * `path` is the library's root folder on the server filesystem. Empty string
--   means "unset" (backfill for pre-1.0 rows); the service rejects empty paths
--   on create/update.
-- * `last_scan_at` is NULL until a scan completes ("Never scanned" in the UI).
-- * `scan_status` is 'idle' | 'scanning', written by the scan orchestrator so
--   live status survives SSE reconnects (SSE is live-only, MAR-048).
ALTER TABLE libraries ADD COLUMN path TEXT NOT NULL DEFAULT '';
ALTER TABLE libraries ADD COLUMN last_scan_at INTEGER;
ALTER TABLE libraries ADD COLUMN scan_status TEXT NOT NULL DEFAULT 'idle';
