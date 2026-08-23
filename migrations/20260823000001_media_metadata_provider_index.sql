-- Index for the admin health fallback bucket: `find_fallback_metadata` /
-- `count_fallback_metadata` filter on `provider = 'fallback'` and (the
-- find query) sort by `updated_at`. Without this index every health/counts
-- request full-scans media_metadata. Mirrors the needs_review index added
-- in 20260815000006 for the identical health-read pattern.
CREATE INDEX idx_media_metadata_provider
    ON media_metadata(provider, updated_at);
