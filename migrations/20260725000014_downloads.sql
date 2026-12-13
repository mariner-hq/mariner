-- Mariner 0.1.0 schema, entity `downloads`.
--
-- Prepared/offline copies of a media item, keyed by a rendition hash so equal
-- requests reuse one artifact.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * downloads
--   * idx_downloads_created
--   * idx_downloads_expiry
--   * idx_downloads_item
--   * idx_downloads_job
--   * idx_downloads_user
--   * idx_downloads_reuse
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE downloads (
    id                   TEXT PRIMARY KEY NOT NULL,
    user_id              TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_item_id        TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    job_id               TEXT REFERENCES jobs(id) ON DELETE SET NULL,

    -- provenance: who asked, from where. Never a gate.
    device_id            TEXT REFERENCES devices(id) ON DELETE SET NULL,
    device_label         TEXT,
    requested_session_id TEXT,

    -- rendition (immutable once queued)
    tier_name            TEXT NOT NULL,
    -- The resolved ladder rung, snapshotted so a later ladder change cannot
    -- alter what this row hashes as or what the worker encodes.
    width                INTEGER NOT NULL,
    height               INTEGER NOT NULL,
    video_bitrate_kbps   INTEGER NOT NULL,
    container            TEXT NOT NULL,
    video_codec          TEXT NOT NULL,
    audio_codec          TEXT NOT NULL,
    subtitle_track_id    TEXT,
    -- Stable hash over (tier, container, codecs, subtitle): the dedupe/reuse key.
    rendition_hash       TEXT NOT NULL,

    -- artifact, populated when the job succeeds
    file_path            TEXT,
    file_size            INTEGER,
    -- Admission estimate (duration × bitrate); also the reservation ledger.
    estimated_bytes      INTEGER NOT NULL,

    created_at           INTEGER NOT NULL,
    ready_at             INTEGER,
    expires_at           INTEGER NOT NULL
);

CREATE INDEX idx_downloads_created ON downloads(created_at DESC);

CREATE INDEX idx_downloads_expiry ON downloads(expires_at);

CREATE INDEX idx_downloads_item ON downloads(media_item_id);

CREATE INDEX idx_downloads_job ON downloads(job_id);

CREATE INDEX idx_downloads_user ON downloads(user_id, created_at DESC);

CREATE INDEX idx_downloads_reuse
    ON downloads(user_id, media_item_id, rendition_hash) WHERE ready_at IS NOT NULL;
