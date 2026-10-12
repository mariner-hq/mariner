-- Search-index sync hardening (ADR-081 amendment).
--
-- Two fixes to the FTS5 sync introduced in 20261009000002:
--
--  * The old `AFTER UPDATE/DELETE` triggers deleted by `entity_type`/
--    `entity_id`, which are UNINDEXED payload columns — every source write
--    therefore scanned the whole FTS index. Enrichment upserts `media_metadata`
--    on the hot path, so this was O(N²) as the library grew. Each FTS row is
--    now addressed by its integer `rowid` through `search_index_rows`, so sync
--    is a rowid seek.
--
--  * Search indexed the raw provider `title`/`overview`, so a manual override
--    was invisible to search. The item rows (and new override triggers) now
--    index the EFFECTIVE (override-aware) title/overview.
--
-- Also drops person indexing: no production predicate ever queried
-- `entity_type='person'` (people search remains the credit-gated `LIKE` path),
-- so those rows were write-only bloat (ADR-081 amendment).

DROP TRIGGER IF EXISTS search_index_metadata_insert;
DROP TRIGGER IF EXISTS search_index_metadata_update;
DROP TRIGGER IF EXISTS search_index_metadata_delete;
DROP TRIGGER IF EXISTS search_index_show_insert;
DROP TRIGGER IF EXISTS search_index_show_update;
DROP TRIGGER IF EXISTS search_index_show_delete;
DROP TRIGGER IF EXISTS search_index_person_insert;
DROP TRIGGER IF EXISTS search_index_person_update;
DROP TRIGGER IF EXISTS search_index_person_delete;

-- entity → FTS rowid. Kept exact by the triggers below; used to delete a row
-- without scanning the FTS table.
CREATE TABLE IF NOT EXISTS search_index_rows (
    entity_type TEXT NOT NULL,
    entity_id   TEXT NOT NULL,
    doc_rowid   INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id)
);

DELETE FROM search_index;
DELETE FROM search_index_rows;

-- Non-episode items, effective title/overview. Episodes are excluded: the
-- items branch requires `season_id IS NULL` and shows match episode titles via
-- the existing LIKE path, so an episode row can never be returned.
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

-- media_metadata → item rows (non-episode only).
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

-- Drop indexes no shipped query selects: the UNIQUE
-- (entity_type, entity_id, provider, metric) autoindex already serves every
-- per-entity probe, and no query filters by (provider, metric) alone.
DROP INDEX IF EXISTS idx_provider_scores_lookup;
DROP INDEX IF EXISTS idx_provider_scores_entity;
