-- Duplicate-review and metadata-presentability indexes (ADR-076 / ADR-077).
--
-- Identity-tier duplicate detection groups media_metadata by (provider,
-- provider_id) with a provider <> 'fallback' filter; the partial index lets
-- that GROUP BY run without a temp B-tree. The resolved list orders by
-- resolved_at, which had no index.
CREATE INDEX idx_media_metadata_provider_identity
    ON media_metadata(provider, provider_id)
    WHERE provider IS NOT NULL AND provider <> 'fallback';

CREATE INDEX idx_duplicate_resolutions_resolved_at
    ON duplicate_resolutions(resolved_at DESC);
