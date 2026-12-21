-- Canonical genre taxonomy: stable concept keys and one uniform media-item
-- join. Rebuilds the genre tables so the new schema starts clean; existing
-- genre tags are dropped (re-enrichment repopulates them) and the old genre
-- provider bindings are cleared. Canonical rows are synced at boot from the
-- compiled catalog; display translations live in the clients' i18n layer.

DROP TABLE media_item_genres;
DROP TABLE genres;
DELETE FROM provider_ids WHERE entity_type = 'genre';

CREATE TABLE genres (
    id          TEXT PRIMARY KEY,
    key         TEXT NOT NULL UNIQUE,
    name        TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE media_item_genres (
    id              TEXT PRIMARY KEY,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    genre_id        TEXT NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, genre_id)
);

CREATE INDEX idx_media_item_genres_media_item_id ON media_item_genres(media_item_id);

CREATE INDEX idx_media_item_genres_genre_id ON media_item_genres(genre_id);
