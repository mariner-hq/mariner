-- Local full-text search index (ADR-077).
--
-- A standalone FTS5 table over effective titles + overviews (items and shows)
-- and person names, kept in sync by triggers on the source tables. The search
-- service replaces its `LIKE '%q%'` title predicate with a ranked `MATCH`,
-- keeping library/rating gating in the same statement so a result and its
-- count cannot drift.
--
-- Decisions:
--   * `unicode61 remove_diacritics 2` so "amelie" matches "Amélie".
--   * entity_type/entity_id/library_id are UNINDEXED payload columns used to
--     join back to the source rows and to gate by library.
--   * Triggers (not the write path) keep the index exact: every metadata /
--     show / person insert, update or delete is reflected, including the
--     cascade paths. DELETE by the unindexed entity columns is supported.
--   * The initial INSERT populates the index from existing rows — index
--     construction, not a legacy-data migration (founding premise).
--
-- All writes to the source tables go through the WriteActor; the triggers are
-- the only writer of `search_index`.

CREATE VIRTUAL TABLE IF NOT EXISTS search_index USING fts5(
    title,
    overview,
    entity_type UNINDEXED,
    entity_id UNINDEXED,
    library_id UNINDEXED,
    tokenize = 'unicode61 remove_diacritics 2'
);

-- Build the index from current data.
INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
SELECT mm.title, COALESCE(mm.overview, ''), 'item', mm.media_item_id, mi.library_id
FROM media_metadata mm
JOIN media_items mi ON mi.id = mm.media_item_id;

INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
SELECT ts.title, COALESCE(ts.overview, ''), 'show', ts.id, ts.library_id
FROM tv_shows ts;

INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
SELECT p.name, '', 'person', p.id, ''
FROM people p;

-- media_metadata → item rows.
CREATE TRIGGER IF NOT EXISTS search_index_metadata_insert
AFTER INSERT ON media_metadata BEGIN
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (
        new.title,
        COALESCE(new.overview, ''),
        'item',
        new.media_item_id,
        (SELECT library_id FROM media_items WHERE id = new.media_item_id)
    );
END;

CREATE TRIGGER IF NOT EXISTS search_index_metadata_update
AFTER UPDATE ON media_metadata BEGIN
    DELETE FROM search_index WHERE entity_type = 'item' AND entity_id = old.media_item_id;
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (
        new.title,
        COALESCE(new.overview, ''),
        'item',
        new.media_item_id,
        (SELECT library_id FROM media_items WHERE id = new.media_item_id)
    );
END;

CREATE TRIGGER IF NOT EXISTS search_index_metadata_delete
AFTER DELETE ON media_metadata BEGIN
    DELETE FROM search_index WHERE entity_type = 'item' AND entity_id = old.media_item_id;
END;

-- tv_shows → show rows.
CREATE TRIGGER IF NOT EXISTS search_index_show_insert
AFTER INSERT ON tv_shows BEGIN
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (new.title, COALESCE(new.overview, ''), 'show', new.id, new.library_id);
END;

CREATE TRIGGER IF NOT EXISTS search_index_show_update
AFTER UPDATE ON tv_shows BEGIN
    DELETE FROM search_index WHERE entity_type = 'show' AND entity_id = old.id;
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (new.title, COALESCE(new.overview, ''), 'show', new.id, new.library_id);
END;

CREATE TRIGGER IF NOT EXISTS search_index_show_delete
AFTER DELETE ON tv_shows BEGIN
    DELETE FROM search_index WHERE entity_type = 'show' AND entity_id = old.id;
END;

-- people → person rows.
CREATE TRIGGER IF NOT EXISTS search_index_person_insert
AFTER INSERT ON people BEGIN
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (new.name, '', 'person', new.id, '');
END;

CREATE TRIGGER IF NOT EXISTS search_index_person_update
AFTER UPDATE ON people BEGIN
    DELETE FROM search_index WHERE entity_type = 'person' AND entity_id = old.id;
    INSERT INTO search_index (title, overview, entity_type, entity_id, library_id)
    VALUES (new.name, '', 'person', new.id, '');
END;

CREATE TRIGGER IF NOT EXISTS search_index_person_delete
AFTER DELETE ON people BEGIN
    DELETE FROM search_index WHERE entity_type = 'person' AND entity_id = old.id;
END;
