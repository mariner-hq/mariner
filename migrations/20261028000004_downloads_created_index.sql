-- The admin Storage list reads every download ordered by `created_at DESC`.
-- Without a supporting index SQLite drives the join from `users` and sorts the
-- whole result (`SCAN u` + temp B-tree) on every 30 s poll. This adds the
-- access path for that ordering; the existing `idx_downloads_user` /
-- `idx_downloads_expiry` / `idx_downloads_reuse` indexes remain for their own
-- queries.
CREATE INDEX IF NOT EXISTS idx_downloads_created ON downloads(created_at DESC);
