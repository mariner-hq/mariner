-- Collections gain TV-show membership alongside media-item membership.
-- A collection can hold whole shows (never episodes as such): the item
-- listing surfaces shows-not-episodes, so the show reference is what makes
-- "add this show" expressible. SQLite cannot relax the NOT NULL on
-- media_item_id in place, so the table is rebuilt.

CREATE TABLE collection_items_new (
    id              TEXT PRIMARY KEY,
    collection_id   TEXT NOT NULL REFERENCES collections(id) ON DELETE CASCADE,
    media_item_id   TEXT REFERENCES media_items(id) ON DELETE CASCADE,
    show_id         TEXT REFERENCES tv_shows(id) ON DELETE CASCADE,
    position        INTEGER NOT NULL,
    created_at      INTEGER NOT NULL,
    -- Exactly one membership kind per row — never both, never neither.
    CHECK ((media_item_id IS NULL) != (show_id IS NULL)),
    UNIQUE(collection_id, media_item_id),
    UNIQUE(collection_id, show_id)
);

INSERT INTO collection_items_new (id, collection_id, media_item_id, position, created_at)
    SELECT id, collection_id, media_item_id, position, created_at
    FROM collection_items;

DROP TABLE collection_items;

ALTER TABLE collection_items_new RENAME TO collection_items;

CREATE INDEX IF NOT EXISTS idx_collection_items_media_item_id ON collection_items(media_item_id);
CREATE INDEX IF NOT EXISTS idx_collection_items_show_id ON collection_items(show_id);
