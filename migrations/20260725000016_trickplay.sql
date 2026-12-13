-- Mariner 0.1.0 schema, entity `trickplay`.
--
-- Generated trickplay sprite sheets and their manifest for a media item.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * trickplay_data
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE trickplay_data (
    id               TEXT PRIMARY KEY,
    media_item_id    TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    frame_count      INTEGER NOT NULL,
    interval_seconds INTEGER NOT NULL,
    thumb_width      INTEGER NOT NULL,
    thumb_height     INTEGER NOT NULL,
    tile_columns     INTEGER NOT NULL,
    tile_rows        INTEGER NOT NULL,
    sprite_path      TEXT NOT NULL,
    manifest_json    TEXT NOT NULL,
    source_mtime     INTEGER NOT NULL,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    UNIQUE(media_item_id)
);
