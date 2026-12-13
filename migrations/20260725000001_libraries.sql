-- Mariner 0.1.0 schema, entity `libraries`.
--
-- Libraries and library-scan bookkeeping: the library rows themselves and the
-- duplicate-file resolution ledger produced by an admin duplicate review.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * libraries
--   * duplicate_resolutions
--   * idx_duplicate_resolutions_resolved_at
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE libraries (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL UNIQUE,
    type        TEXT NOT NULL CHECK(type IN ('movie', 'tv', 'music', 'other')),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    path        TEXT NOT NULL DEFAULT '',
    last_scan_at INTEGER,
    scan_status TEXT NOT NULL DEFAULT 'idle',
    trickplay_enabled BOOLEAN NOT NULL DEFAULT 1,
    enrichment_status TEXT NOT NULL DEFAULT 'idle',
    enrichment_done INTEGER NOT NULL DEFAULT 0,
    enrichment_total INTEGER NOT NULL DEFAULT 0,
    enrichment_failed INTEGER NOT NULL DEFAULT 0,
    probe_status TEXT NOT NULL DEFAULT 'idle',
    probe_done INTEGER NOT NULL DEFAULT 0,
    probe_total INTEGER NOT NULL DEFAULT 0,
    probe_failed INTEGER NOT NULL DEFAULT 0,
    enrichment_episodes_written INTEGER NOT NULL DEFAULT 0
);

CREATE TABLE duplicate_resolutions (
    id          TEXT PRIMARY KEY,
    group_key   TEXT NOT NULL UNIQUE,
    action      TEXT NOT NULL CHECK (action IN ('acknowledge', 'remove')),
    resolved_by TEXT,
    resolved_at INTEGER NOT NULL
);

CREATE INDEX idx_duplicate_resolutions_resolved_at
    ON duplicate_resolutions(resolved_at DESC);
