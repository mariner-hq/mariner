-- Mariner 0.1.0 schema, entity `media_metadata`.
--
-- Editorial metadata for a media item, the admin overrides layered on top of
-- it, and the provider identity/score tables that cross-reference entities by
-- (entity_type, entity_id).
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * media_metadata
--   * metadata_overrides
--   * provider_ids
--   * provider_scores
--   * idx_media_metadata_provider
--   * idx_media_metadata_provider_identity
--   * idx_media_metadata_needs_review
--   * idx_media_metadata_mariner_score
--   * idx_media_metadata_mariner_popularity
--   * idx_provider_ids_entity
--   * idx_provider_ids_key
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE media_metadata (
    id              TEXT PRIMARY KEY,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE RESTRICT,
    title           TEXT NOT NULL,
    year            INTEGER,
    runtime         INTEGER,
    overview        TEXT,
    poster_url      TEXT,
    provider        TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    provider_id     TEXT,
    release_date    TEXT,
    vote_average    REAL,
    vote_count      INTEGER,
    content_rating  TEXT,
    needs_review    INTEGER NOT NULL DEFAULT 0,
    air_date        INTEGER,
    still_url       TEXT,
    tagline         TEXT,
    budget          INTEGER,
    revenue         INTEGER,
    status          TEXT,
    original_language TEXT,
    original_country  TEXT,
    absolute_number INTEGER,
    finale_type     TEXT,
    production_code TEXT,
    episode_type    TEXT,
    backdrop_url    TEXT,
    mariner_score   REAL,
    mariner_popularity REAL,
    UNIQUE(media_item_id)
);

CREATE TABLE metadata_overrides (
    id              TEXT PRIMARY KEY,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE RESTRICT,
    field_name      TEXT NOT NULL,
    override_value  TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, field_name)
);

CREATE TABLE provider_ids (
    id           TEXT PRIMARY KEY,
    entity_type  TEXT NOT NULL CHECK(entity_type IN
                   ('movie','show','season','episode','person','genre','company')),
    entity_id    TEXT NOT NULL,
    provider     TEXT NOT NULL,
    provider_key TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    UNIQUE(entity_type, provider, provider_key)
);

CREATE TABLE provider_scores (
    id           TEXT PRIMARY KEY,
    entity_type  TEXT NOT NULL CHECK(entity_type IN
                   ('movie','show','season','episode')),
    entity_id    TEXT NOT NULL,
    provider     TEXT NOT NULL,
    metric       TEXT NOT NULL CHECK(metric IN
                   ('user_rating','critic_rating','popularity')),
    value        REAL NOT NULL,
    scale_min    REAL NOT NULL,
    scale_max    REAL NOT NULL,
    sample_size  INTEGER,
    normalized   REAL NOT NULL,
    updated_at   INTEGER NOT NULL,
    UNIQUE(entity_type, entity_id, provider, metric)
);

CREATE INDEX idx_media_metadata_provider
    ON media_metadata(provider, updated_at);

CREATE INDEX idx_media_metadata_provider_identity
    ON media_metadata(provider, provider_id)
    WHERE provider IS NOT NULL AND provider <> 'fallback';

CREATE INDEX idx_media_metadata_needs_review
    ON media_metadata(needs_review, updated_at);

CREATE INDEX idx_media_metadata_mariner_score
    ON media_metadata(mariner_score);

CREATE INDEX idx_media_metadata_mariner_popularity
    ON media_metadata(mariner_popularity);

CREATE INDEX idx_provider_ids_entity ON provider_ids(entity_type, entity_id);

CREATE INDEX idx_provider_ids_key     ON provider_ids(provider, provider_key);
