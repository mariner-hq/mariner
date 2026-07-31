-- MAR-019: Genre taxonomy data model
--
-- Flat genre taxonomy with a many-to-many join to media_items.
-- Genres attach at the media_item_id level uniformly for both movies and TV
-- (see MAR-019 design decision).
--
-- Design decisions:
--   * genres.id and media_item_genres.media_item_id / genre_id FKs both use
--     ON DELETE CASCADE — a deliberate exception to ADR-011's RESTRICT-everywhere
--     default, matching the same pattern as MAR-016's collection_items. Losing a
--     genre tag when the item or genre itself is deleted is not meaningful data
--     loss the way losing a whole media_item row would be. The genres.name row
--     itself has no FK to anything and isn't deleted as a side effect of anything.
--   * UNIQUE(name) on genres — prevents duplicate genre names.
--   * UNIQUE(media_item_id, genre_id) on media_item_genres — prevents tagging
--     the same item twice with the same genre.
--   * No genre hierarchy/subgenres in v1 — flat list only.
--   * No provider_id/genre_id fields in v1 — genre population from providers
--     is deferred to MAR-024.
--   * Explicit index idx_media_item_genres_genre_id on (genre_id) — needed for
--     reverse genre→item lookups. The UNIQUE(media_item_id, genre_id) implicit
--     index has media_item_id as its leftmost column, so genre_id-only queries
--     cannot use it.

CREATE TABLE IF NOT EXISTS genres (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT    NOT NULL UNIQUE,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS media_item_genres (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    genre_id        INTEGER NOT NULL REFERENCES genres(id) ON DELETE CASCADE,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, genre_id)
);

-- Explicit index on (genre_id) for reverse lookups: "find all items tagged
-- with this genre". The UNIQUE(media_item_id, genre_id) index covers
-- per-item genre lookups (leftmost column) but not per-genre item lookups.
CREATE INDEX IF NOT EXISTS idx_media_item_genres_genre_id ON media_item_genres(genre_id);
