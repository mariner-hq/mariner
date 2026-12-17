-- Localized person names are owned by the `people` row: rebuilding the table
-- adds the missing FK with ON DELETE CASCADE and drops any orphaned rows left
-- by pre-FK deletes. SQLite cannot ALTER a table to add a foreign key, so the
-- table is recreated in place with the same columns and primary key.

ALTER TABLE person_translations RENAME TO person_translations_old;

CREATE TABLE person_translations (
    person_id        TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    language         TEXT NOT NULL CHECK (language IN ('en', 'ar', 'de', 'es', 'fr', 'pt')),
    field            TEXT NOT NULL CHECK (field IN ('name')),
    value            TEXT NOT NULL,
    normalized_value TEXT NOT NULL,
    source           TEXT NOT NULL,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    PRIMARY KEY (person_id, language, field)
);

INSERT INTO person_translations
    (person_id, language, field, value, normalized_value, source, created_at, updated_at)
SELECT person_id, language, field, value, normalized_value, source, created_at, updated_at
FROM person_translations_old
WHERE person_id IN (SELECT id FROM people);

DROP TABLE person_translations_old;
