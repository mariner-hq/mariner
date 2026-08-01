-- MAR-022: Favorites / watchlist
--
-- Backing table for the "+ Add to Watchlist" button on the Home Dashboard
-- hero and the Movie Detail page.
--
-- Design decisions:
--   * BOTH FKs use ON DELETE CASCADE — deliberately different from
--     collections.owner_user_id's ON DELETE RESTRICT (MAR-016). A
--     collection has its own identity worth preserving (a name, a curated
--     order) even if its owner is deleted, which is why MAR-016 chose
--     RESTRICT. A favorite is not an independent entity — it is purely a
--     marker with no identity of its own beyond the (user, item) pair —
--     so cascading it away when either side disappears loses nothing
--     worth preserving. Stated explicitly so the difference from
--     collections' FK choice reads as deliberate, not inconsistent.
--   * UNIQUE(user_id, media_item_id) prevents duplicate watchlist entries.
--   * Explicit index idx_user_favorites_media_item_id on (media_item_id) —
--     the UNIQUE(user_id, media_item_id) implicit index has user_id as its
--     leftmost column, so it does not cover media_item_id-only lookups
--     (reverse "who favorited this item" queries, and the FK check scan
--     when a media_item is deleted). Same reasoning as
--     idx_collection_items_media_item_id (MAR-016).
--   * All timestamps are Unix epoch seconds stored as INTEGER.

CREATE TABLE IF NOT EXISTS user_favorites (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    user_id         INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    created_at      INTEGER NOT NULL,
    UNIQUE(user_id, media_item_id)
);

CREATE INDEX IF NOT EXISTS idx_user_favorites_media_item_id ON user_favorites(media_item_id);
