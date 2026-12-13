-- Mariner 0.1.0 schema, entity `search`.
--
-- The FTS5 search index, its row-id mapping table, the vocabulary helper and
-- the nine triggers that keep the index in sync with media metadata,
-- overrides and shows. Ordered last: the triggers depend on those tables.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * search_index
--   * search_index_rows
--   * search_vocab
--   * search_index_metadata_insert
--   * search_index_metadata_update
--   * search_index_metadata_delete
--   * search_index_override_insert
--   * search_index_override_update
--   * search_index_override_delete
--   * search_index_show_insert
--   * search_index_show_update
--   * search_index_show_delete
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE VIRTUAL TABLE search_index USING fts5(
    title,
    overview,
    entity_type UNINDEXED,
    entity_id UNINDEXED,
    library_id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TABLE search_index_rows (
    entity_type TEXT NOT NULL,
    entity_id   TEXT NOT NULL,
    doc_rowid   INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);

CREATE VIRTUAL TABLE search_vocab USING fts5vocab(search_index, 'row');

CREATE TRIGGER search_index_metadata_insert
AFTER INSERT ON media_metadata
WHEN EXISTS (SELECT 1 FROM media_items WHERE id = new.media_item_id AND season_id IS NULL)
BEGIN
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (
        COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'title'),
            new.title, ''),
        COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'overview'),
            new.overview, ''),
        'item',
        new.media_item_id,
        (SELECT library_id FROM media_items WHERE id = new.media_item_id)
    );
    INSERT OR REPLACE INTO search_index_rows (entity_type, entity_id, doc_rowid)
    VALUES ('item', new.media_item_id, last_insert_rowid());
END;

CREATE TRIGGER search_index_metadata_update
AFTER UPDATE ON media_metadata
WHEN old.title IS NOT new.title OR old.overview IS NOT new.overview
BEGIN
    DELETE FROM search_index
    WHERE rowid = (SELECT doc_rowid FROM search_index_rows
                   WHERE entity_type = 'item' AND entity_id = old.media_item_id);
    DELETE FROM search_index_rows
    WHERE entity_type = 'item' AND entity_id = old.media_item_id;

    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    SELECT
        COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'title'),
            new.title, ''),
        COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'overview'),
            new.overview, ''),
        'item',
        new.media_item_id,
        mi.library_id
    FROM media_items mi
    WHERE mi.id = new.media_item_id AND mi.season_id IS NULL;

    INSERT OR REPLACE INTO search_index_rows (entity_type, entity_id, doc_rowid)
    SELECT 'item', new.media_item_id, last_insert_rowid()
    WHERE EXISTS (SELECT 1 FROM media_items WHERE id = new.media_item_id AND season_id IS NULL);
END;

CREATE TRIGGER search_index_metadata_delete
AFTER DELETE ON media_metadata
BEGIN
    DELETE FROM search_index
    WHERE rowid = (SELECT doc_rowid FROM search_index_rows
                   WHERE entity_type = 'item' AND entity_id = old.media_item_id);
    DELETE FROM search_index_rows
    WHERE entity_type = 'item' AND entity_id = old.media_item_id;
END;

CREATE TRIGGER search_index_override_insert
AFTER INSERT ON metadata_overrides
WHEN new.field_name IN ('title', 'overview')
BEGIN
    UPDATE search_index SET
        title = COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'title'),
            (SELECT title FROM media_metadata WHERE media_item_id = new.media_item_id), ''),
        overview = COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'overview'),
            (SELECT overview FROM media_metadata WHERE media_item_id = new.media_item_id), '')
    WHERE rowid = (SELECT doc_rowid FROM search_index_rows
                   WHERE entity_type = 'item' AND entity_id = new.media_item_id);
END;

CREATE TRIGGER search_index_override_update
AFTER UPDATE ON metadata_overrides
WHEN old.field_name IN ('title', 'overview') OR new.field_name IN ('title', 'overview')
BEGIN
    UPDATE search_index SET
        title = COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'title'),
            (SELECT title FROM media_metadata WHERE media_item_id = new.media_item_id), ''),
        overview = COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = new.media_item_id AND field_name = 'overview'),
            (SELECT overview FROM media_metadata WHERE media_item_id = new.media_item_id), '')
    WHERE rowid = (SELECT doc_rowid FROM search_index_rows
                   WHERE entity_type = 'item' AND entity_id = new.media_item_id);
END;

CREATE TRIGGER search_index_override_delete
AFTER DELETE ON metadata_overrides
WHEN old.field_name IN ('title', 'overview')
BEGIN
    UPDATE search_index SET
        title = COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = old.media_item_id AND field_name = 'title'),
            (SELECT title FROM media_metadata WHERE media_item_id = old.media_item_id), ''),
        overview = COALESCE(
            (SELECT override_value FROM metadata_overrides
             WHERE media_item_id = old.media_item_id AND field_name = 'overview'),
            (SELECT overview FROM media_metadata WHERE media_item_id = old.media_item_id), '')
    WHERE rowid = (SELECT doc_rowid FROM search_index_rows
                   WHERE entity_type = 'item' AND entity_id = old.media_item_id);
END;

CREATE TRIGGER search_index_show_insert
AFTER INSERT ON tv_shows
BEGIN
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (new.title, COALESCE(new.overview, ''), 'show', new.id, new.library_id);
    INSERT OR REPLACE INTO search_index_rows (entity_type, entity_id, doc_rowid)
    VALUES ('show', new.id, last_insert_rowid());
END;

CREATE TRIGGER search_index_show_update
AFTER UPDATE ON tv_shows
WHEN old.title IS NOT new.title OR old.overview IS NOT new.overview
BEGIN
    DELETE FROM search_index
    WHERE rowid = (SELECT doc_rowid FROM search_index_rows
                   WHERE entity_type = 'show' AND entity_id = old.id);
    DELETE FROM search_index_rows WHERE entity_type = 'show' AND entity_id = old.id;

    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (new.title, COALESCE(new.overview, ''), 'show', new.id, new.library_id);
    INSERT OR REPLACE INTO search_index_rows (entity_type, entity_id, doc_rowid)
    VALUES ('show', new.id, last_insert_rowid());
END;

CREATE TRIGGER search_index_show_delete
AFTER DELETE ON tv_shows
BEGIN
    DELETE FROM search_index
    WHERE rowid = (SELECT doc_rowid FROM search_index_rows
                   WHERE entity_type = 'show' AND entity_id = old.id);
    DELETE FROM search_index_rows WHERE entity_type = 'show' AND entity_id = old.id;
END;
