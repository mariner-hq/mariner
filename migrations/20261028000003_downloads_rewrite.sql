-- MAR-161: downloads become durable prepared copies on the on-demand queue.
--
-- The old row was a cache record written only *after* a synchronous transcode
-- finished: no status, no progress, no device provenance, and the manager was
-- empty while work ran. A download is now created up front and owns the
-- artifact; execution state lives on its `jobs` row.
--
-- Pre-alpha: no data to preserve (founding premise), so the table is rebuilt
-- rather than altered. `expires_at` is NOT NULL: creation time + TTL is the
-- hard upper bound for an unfinished row, and success re-bases it on
-- `ready_at` so a long transcode never eats the retention window.
--
-- Deliberate RESTRICT-by-default exceptions (ADR-074):
--   - `device_id` is SET NULL: revoking a device must not delete a user's
--     download. `device_label` snapshots the cosmetic label so attribution
--     survives the revoke.
--   - `requested_session_id` and `subtitle_track_id` are provenance snapshots
--     with no FK: pruning sessions/tracks must not erase what produced the file.
--   - `job_id` is SET NULL: pruning a finished job never deletes the artifact;
--     the cleanup job skips jobs still referenced by a live download.

DROP TABLE downloads;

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

CREATE INDEX idx_downloads_user ON downloads(user_id, created_at DESC);
CREATE INDEX idx_downloads_item ON downloads(media_item_id);
CREATE INDEX idx_downloads_expiry ON downloads(expires_at);
CREATE INDEX idx_downloads_job ON downloads(job_id);
-- Ready-artifact reuse for the same rendition.
CREATE INDEX idx_downloads_reuse
    ON downloads(user_id, media_item_id, rendition_hash) WHERE ready_at IS NOT NULL;
