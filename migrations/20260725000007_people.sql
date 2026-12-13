-- Mariner 0.1.0 schema, entity `people`.
--
-- People, companies, their artwork, and the credit joins that attach either
-- to a media item.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * people
--   * companies
--   * people_images
--   * media_item_cast
--   * media_item_crew
--   * media_item_companies
--   * idx_people_name
--   * idx_people_images_person_id
--   * idx_companies_name
--   * idx_media_item_cast_media_item_id
--   * idx_media_item_cast_person_id
--   * idx_media_item_crew_media_item_id
--   * idx_media_item_crew_person_id
--   * idx_media_item_companies_media_item_id
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE people (
    id            TEXT PRIMARY KEY,
    name          TEXT    NOT NULL,
    provider_id   TEXT,
    headshot_url  TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE TABLE companies (
    id          TEXT PRIMARY KEY,
    name        TEXT NOT NULL,
    provider_id TEXT,
    slug        TEXT,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL
);

CREATE TABLE people_images (
    id            TEXT PRIMARY KEY,               -- uuid v7, app-generated (ADR-030)
    person_id     TEXT NOT NULL REFERENCES people(id) ON DELETE RESTRICT,
    kind          TEXT NOT NULL,                  -- 'headshot' today; future kinds allowed
    provider      TEXT NOT NULL,                  -- 'tmdb' | 'tvdb' | ...
    url           TEXT NOT NULL,                  -- origin URL (source of truth)
    width         INTEGER,
    height        INTEGER,
    language      TEXT,
    score         REAL,
    sort          INTEGER,
    content_type  TEXT,                           -- filled on first cache write
    cached_at     INTEGER,                        -- NULL until cached
    cached_size   INTEGER,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL,
    UNIQUE(person_id, kind, url)
);

CREATE TABLE media_item_cast (
    id              TEXT PRIMARY KEY,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    person_id       TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    character_name  TEXT,
    billing_order   INTEGER,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, person_id, character_name)
);

CREATE TABLE media_item_crew (
    id              TEXT PRIMARY KEY,
    media_item_id   TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    person_id       TEXT NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    job             TEXT    NOT NULL,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, person_id, job)
);

CREATE TABLE media_item_companies (
    id            TEXT PRIMARY KEY,
    media_item_id TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    company_id    TEXT NOT NULL REFERENCES companies(id) ON DELETE CASCADE,
    created_at    INTEGER NOT NULL,
    UNIQUE(media_item_id, company_id)
);

CREATE INDEX idx_people_name ON people(name);

CREATE INDEX idx_people_images_person_id
    ON people_images(person_id);

CREATE INDEX idx_companies_name ON companies(name);

CREATE INDEX idx_media_item_cast_media_item_id ON media_item_cast(media_item_id);

CREATE INDEX idx_media_item_cast_person_id ON media_item_cast(person_id);

CREATE INDEX idx_media_item_crew_media_item_id ON media_item_crew(media_item_id);

CREATE INDEX idx_media_item_crew_person_id ON media_item_crew(person_id);

CREATE INDEX idx_media_item_companies_media_item_id ON media_item_companies(media_item_id);
