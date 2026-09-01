-- MAR-045 (2B) — per-(show, season) analysis freshness + status (D-7).
-- The queue is reconstructible from this table + probe state; "nothing found"
-- is a completed result; a failure is a failed row, never nothing-found.
-- Retries are gated by attempt_count + analyzed_at (backoff + ceiling, D-7).

CREATE TABLE IF NOT EXISTS marker_analysis (
    show_id            TEXT NOT NULL REFERENCES tv_shows(id) ON DELETE CASCADE,
    season_id          TEXT NOT NULL REFERENCES tv_seasons(id) ON DELETE CASCADE,
    status             TEXT NOT NULL CHECK (status IN ('pending', 'completed', 'failed')),
    episode_set_hash   TEXT NOT NULL,
    episode_count      INTEGER NOT NULL,
    algorithm_version  INTEGER NOT NULL,
    intro_found        INTEGER,
    credits_found      INTEGER,
    last_error         TEXT,
    attempt_count      INTEGER NOT NULL DEFAULT 0,
    analyzed_at        INTEGER,
    created_at         INTEGER NOT NULL,
    updated_at         INTEGER NOT NULL,
    PRIMARY KEY (show_id, season_id)
);
