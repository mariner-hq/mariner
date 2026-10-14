-- Local full-text search index (ADR-081).
--
-- A standalone FTS5 table over the EFFECTIVE (override-aware) item titles and
-- overviews (non-episode) plus show titles and overviews, kept in sync by
-- triggers on the source tables. The search service replaces its `LIKE '%q%'`
-- title predicate with a ranked `MATCH`, keeping library/rating gating in the
-- same statement so a result and its count cannot drift.
--
-- Decisions:
--   * `unicode61 remove_diacritics 2` so "amelie" matches "Amélie".
--   * entity_type/entity_id/library_id are UNINDEXED payload columns used to
--     join back to the source rows and to gate by library.
--   * Each FTS row is addressed by its integer `rowid` through the
--     `search_index_rows` map. Trigger deletes therefore seek the row instead
--     of scanning the whole FTS index (enrichment upserts `media_metadata` on
--     the hot path, so a by-payload delete was O(N²) as a library grew).
--   * Item rows carry the effective title/overview (override-aware), with
--     triggers on `metadata_overrides` so a manually edited title is
--     searchable.
--   * Episodes are not indexed: the items branch requires `season_id IS NULL`,
--     and shows match episode titles via the existing LIKE path, so an episode
--     row could never be returned. People are not indexed either: no production
--     predicate queries `entity_type='person'` (people search remains the
--     credit-gated LIKE path), so those rows were write-only bloat.
--   * The initial INSERT populates the index from existing rows — index
--     construction, not a legacy-data migration (founding premise).
--
-- All writes to the source tables go through the WriteActor; the triggers are
-- the only writer of `search_index`. The fuzzy vocabulary view (`search_vocab`)
-- lives in the next migration.

CREATE VIRTUAL TABLE IF NOT EXISTS search_index USING fts5(
    title,
    overview,
    entity_type UNINDEXED,
    entity_id UNINDEXED,
    library_id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- entity → FTS rowid. Kept exact by the triggers below; used to delete a row
-- without scanning the FTS table.
CREATE TABLE IF NOT EXISTS search_index_rows (
    entity_type TEXT NOT NULL,
    entity_id   TEXT NOT NULL,
    doc_rowid   INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);

-- Build the index from current data, then map every row to its rowid.
INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
SELECT
    COALESCE(ov_title.override_value, mm.title, ''),
    COALESCE(ov_overview.override_value, mm.overview, ''),
    'item',
    mm.media_item_id,
    mi.library_id
FROM media_metadata mm
JOIN media_items mi ON mi.id = mm.media_item_id
LEFT JOIN metadata_overrides ov_title
    ON ov_title.media_item_id = mm.media_item_id AND ov_title.field_name = 'title'
LEFT JOIN metadata_overrides ov_overview
    ON ov_overview.media_item_id = mm.media_item_id AND ov_overview.field_name = 'overview'
WHERE mi.season_id IS NULL;

INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
SELECT ts.title, COALESCE(ts.overview, ''), 'show', ts.id, ts.library_id
FROM tv_shows ts;

INSERT INTO search_index_rows (entity_type, entity_id, doc_rowid)
SELECT entity_type, entity_id, rowid FROM search_index;

-- media_metadata → item rows (non-episode only, effective title/overview).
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

-- tv_shows → show rows.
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

-- metadata_overrides → refresh the item's effective title/overview.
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
