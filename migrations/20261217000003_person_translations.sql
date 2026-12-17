-- Display-only localized names for people (actors/staff). Identity and
-- reconciliation stay on `people.name` + provider ids; these rows only change
-- what the API renders for the viewer's language.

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
