-- Collections and collection_items for playlist / grouping support (MAR-016).
--
-- Design notes:
--   * collections.owner_user_id uses ON DELETE RESTRICT — deleting a user
--     should not silently orphan or destroy their collections (default
--     per ADR-011, consistent with all other FK constraints).
--   * collection_items.media_item_id uses ON DELETE CASCADE — a deliberate,
--     documented exception to ADR-011's RESTRICT-everywhere default (see
--     ADR-011 rationale in .agent/tasks.md MAR-016). Losing the join-row
--     when a media item is deleted just shrinks a collection by one item;
--     it isn't data loss the way losing a whole media_item row would be.
--   * collection_items.collection_id also uses ON DELETE CASCADE — deleting
--     a collection should remove its membership rows (they have no meaning
--     without the parent collection).
--   * position is an integer for manual sort ordering within a collection.
--     Items are expected to be densely ordered (0, 1, 2, ...) but the schema
--     does not enforce this — gaps or duplicates in position are handled
--     at the application layer.
--   * UNIQUE(collection_id, media_item_id) prevents duplicate membership.
--   * All timestamps are Unix epoch seconds stored as INTEGER.

CREATE TABLE IF NOT EXISTS collections (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    name            TEXT NOT NULL,
    owner_user_id   INTEGER NOT NULL REFERENCES users(id) ON DELETE RESTRICT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_collections_owner_user_id ON collections(owner_user_id);

CREATE TABLE IF NOT EXISTS collection_items (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    collection_id   INTEGER NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    position        INTEGER NOT NULL,
    created_at      INTEGER NOT NULL,
    UNIQUE(collection_id, media_item_id)
);

CREATE INDEX IF NOT EXISTS idx_collection_items_collection_id ON collection_items(collection_id);
CREATE INDEX IF NOT EXISTS idx_collection_items_media_item_id ON collection_items(media_item_id);
