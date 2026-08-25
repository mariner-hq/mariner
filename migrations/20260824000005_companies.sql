-- ADI-001 / ADR-067: first-class companies (Phase 7 — companies were returned by
-- providers but never persisted). Mirrors the `genres` + `media_item_genres`
-- pattern. Identity is recorded in `provider_ids` (entity_type='company').

-- No UNIQUE constraint on `companies.name`: two different companies can share
-- a name, so correct identity is via the `provider_ids` registry (ADI-001).
CREATE TABLE IF NOT EXISTS companies (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    provider_id TEXT,
    slug        TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_companies_name ON companies(name);

-- Join table attaching companies to media items (mirrors media_item_genres).
-- UNIQUE(media_item_id, company_id) dedupes a provider that returns the same
-- company twice in one response (the write path's INSERT OR IGNORE can only
-- dedupe against a UNIQUE target) and serves per-item lookups (leftmost
-- column) — no separate item index, matching the index discipline used by
-- media_item_genres.
CREATE TABLE IF NOT EXISTS media_item_companies (
    id            TEXT PRIMARY KEY,
    media_item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    created_at    INTEGER NOT NULL,
    UNIQUE(media_item_id, company_id)
);
