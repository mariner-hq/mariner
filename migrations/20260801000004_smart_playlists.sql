-- Smart playlists (MAR-026) — rule-based playlists evaluated at read time.
--
-- Design notes:
--   * `rules` is a JSON array of {field, operator, value} clauses, validated
--     at create/update time in the service layer. The CHECK(json_valid(rules))
--     guard makes corrupt rules impossible at the schema level (bundled SQLite
--     is 3.51.3, so json_valid is available).
--   * `sort_order` is result-level ordering ("added_desc", "rating_desc", ...),
--     stored as the bare enum string. NULL means the default (added_desc).
--   * `owner_user_id` uses ON DELETE RESTRICT — deliberate, same rationale as
--     MAR-016's collections.owner_user_id: a smart playlist is an entity with
--     identity (a name, a saved query) worth preserving even if its owner is
--     deleted. Contrast with favorites/playback_state which CASCADE because
--     they are pure (user, item) markers with no identity of their own.
--   * No UNIQUE(owner_user_id, name) — duplicate names within a user are
--     allowed at the application layer, same convention as collections.

CREATE TABLE IF NOT EXISTS smart_playlists (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    owner_user_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    name            TEXT NOT NULL,
    rules           TEXT NOT NULL CHECK (json_valid(rules)),
    sort_order      TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

-- Covers the list-for-owner query and the FK check scan when a user is
-- deleted (RESTRICT still needs to find referencing rows).
CREATE INDEX IF NOT EXISTS idx_smart_playlists_owner_user_id
    ON smart_playlists(owner_user_id);
