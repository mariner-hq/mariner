-- Initial schema: libraries, media_items, media_metadata, metadata_overrides, users
--
-- Design notes (see .agent/decisions.md for full rationale):
--   * Foreign keys use ON DELETE RESTRICT — no silent cascading (ADR-011).
--   * Manual edits are stored in metadata_overrides, not by overwriting provider
--     values (no silent data loss).
--   * All timestamps are Unix epoch seconds stored as INTEGER.
--   * Password hashes are PHC-format strings (Argon2id, decided here not per-task).
--   * media_items has UNIQUE(library_id, path) as a schema-level guard against
--     duplicate file insertions.
--   * libraries.name has UNIQUE so the name is a reliable human-facing identifier.
--   * metadata_overrides now tracks updated_at for override auditability.

CREATE TABLE IF NOT EXISTS libraries (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    name        TEXT NOT NULL UNIQUE,
    type        TEXT NOT NULL CHECK(type IN ('movie', 'tv', 'music', 'other')),
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS media_items (
    id          INTEGER PRIMARY KEY AUTOINCREMENT,
    library_id  INTEGER NOT NULL REFERENCES libraries(id) ON DELETE RESTRICT,
    path        TEXT NOT NULL,
    size        INTEGER NOT NULL,
    mtime       INTEGER NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    UNIQUE(library_id, path)
);

CREATE INDEX IF NOT EXISTS idx_media_items_library_id ON media_items(library_id);

CREATE TABLE IF NOT EXISTS media_metadata (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE RESTRICT,
    title           TEXT NOT NULL,
    year            INTEGER,
    runtime         INTEGER,
    overview        TEXT,
    poster_url      TEXT,
    provider        TEXT,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    UNIQUE(media_item_id)
);

CREATE INDEX IF NOT EXISTS idx_media_metadata_media_item_id ON media_metadata(media_item_id);

CREATE TABLE IF NOT EXISTS metadata_overrides (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE RESTRICT,
    field_name      TEXT NOT NULL,
    override_value  TEXT NOT NULL,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, field_name)
);

CREATE INDEX IF NOT EXISTS idx_metadata_overrides_media_item_id ON metadata_overrides(media_item_id);

CREATE TABLE IF NOT EXISTS users (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    username        TEXT NOT NULL UNIQUE,
    password_hash   TEXT NOT NULL,
    display_name    TEXT,
    is_admin        INTEGER NOT NULL DEFAULT 0,
    created_at      INTEGER NOT NULL,
    updated_at      INTEGER NOT NULL
);
