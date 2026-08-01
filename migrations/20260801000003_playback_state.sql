-- MAR-025: Playback resume state
--
-- Backing table for per-user resume positions and the "continue watching"
-- surface. Written by the player periodically (e.g. every 10s) and on
-- pause/stop — never on every frame — as an upsert, not an append-only log.
--
-- Design decisions:
--   * BOTH FKs use ON DELETE CASCADE — deliberately different from
--     collections.owner_user_id's ON DELETE RESTRICT (MAR-016), and the
--     same choice as user_favorites (MAR-022). A playback position has no
--     independent identity worth preserving once the user or the item is
--     gone; cascading it away loses nothing worth preserving.
--   * position_seconds / duration_seconds are REAL (fractional) —
--     consistent with media_technical_info.duration_seconds (MAR-021);
--     whole-second rounding would corrupt playback/seek math.
--   * completed INTEGER 0/1 — set when a position update reaches >=95% of
--     duration (MAR-025 completion threshold, mirrors credits-skipping).
--     Completed rows leave the continue-watching surface. sqlx maps
--     INTEGER to Rust bool.
--   * UNIQUE(user_id, media_item_id) — exactly one row per pair; the
--     upsert's ON CONFLICT targets this constraint.
--   * Explicit index idx_playback_state_media_item_id on (media_item_id) —
--     the UNIQUE(user_id, media_item_id) implicit index has user_id as its
--     leftmost column, so it does not cover media_item_id-only lookups
--     (reverse item→user queries, and the FK check scan when a media_item
--     is deleted). Same reasoning as idx_user_favorites_media_item_id
--     (MAR-022).
--   * All timestamps are Unix epoch seconds stored as INTEGER.
--   * Single-owner default until MAR-033/034: user_id is populated with one
--     default "owner" account created at first run (see PlaybackService).
--     This schema does not change when multi-user lands — only the number
--     of distinct user_id values does.

CREATE TABLE IF NOT EXISTS playback_state (
    id               INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id          INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_item_id    INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position_seconds REAL NOT NULL,
    duration_seconds REAL NOT NULL,
    completed        INTEGER NOT NULL DEFAULT 0,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    UNIQUE(user_id, media_item_id)
);

CREATE INDEX IF NOT EXISTS idx_playback_state_media_item_id ON playback_state(media_item_id);
