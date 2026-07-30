-- MAR-018: Music artist/album data model
--
-- Adds grouping for music: artists, albums, and track-level media_item links.
--
-- Design decisions:
--   - No disc-number support in v1 (multi-disc "track 1" collisions expected)
--   - No UNIQUE(album_id, track_number) constraint — would incorrectly reject
--     multi-disc albums. Revisit with disc-number support.
--   - ON DELETE RESTRICT on artist→album FK and album→media_item FK, matching
--     ADR-011's RESTRICT-everywhere default.
--   - UNIQUE(name) on artists — prevents duplicate artists. Consistent with
--     UNIQUE(name) on libraries.
--   - UNIQUE(artist_id, title) on albums — prevents duplicate album titles
--     under the same artist. The implicit index also serves as the lookup index
--     for find_by_artist_id (leftmost column), so no standalone artist_id index
--     is needed.

CREATE TABLE artists (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT    NOT NULL UNIQUE,
    provider_id TEXT,
    provider    TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE albums (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    artist_id   INTEGER NOT NULL REFERENCES artists(id) ON DELETE RESTRICT,
    title       TEXT    NOT NULL,
    year        INTEGER,
    provider_id TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    UNIQUE(artist_id, title)
);

ALTER TABLE media_items ADD COLUMN album_id     INTEGER REFERENCES albums(id) ON DELETE RESTRICT;
ALTER TABLE media_items ADD COLUMN track_number INTEGER;
