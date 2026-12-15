-- Scheduled metadata/artwork refresh: one verdict row per matched movie or show.
--
-- Per-subject state/retry ledger (the media_probe_state / marker_analysis
-- pattern). Absence means never refreshed. entity_id is polymorphic (a movie
-- item id or a show id), so there is no SQL FK; the WriteActor delete handlers
-- clear rows with the entity.
--
-- Objects in this file:
--   * metadata_refresh_state
--   * idx_metadata_refresh_state_due
--   * idx_metadata_refresh_state_provider
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE metadata_refresh_state (
    entity_type      TEXT NOT NULL CHECK (entity_type IN ('movie', 'show')),
    entity_id        TEXT NOT NULL,
    provider         TEXT NOT NULL,
    provider_key     TEXT NOT NULL,
    last_success_at  INTEGER,
    last_attempt_at  INTEGER,
    attempt_count    INTEGER NOT NULL DEFAULT 0,
    last_error       TEXT,
    next_attempt_at  INTEGER,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);

CREATE INDEX idx_metadata_refresh_state_due
    ON metadata_refresh_state(last_success_at, next_attempt_at);

CREATE INDEX idx_metadata_refresh_state_provider
    ON metadata_refresh_state(provider);
