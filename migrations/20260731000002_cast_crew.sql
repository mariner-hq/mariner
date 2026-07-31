-- MAR-020: Cast & crew data model
--
-- People table stores actors, directors, writers, etc.
-- Two join tables link people to media_items for cast (acting roles) and
-- crew (production roles).
--
-- Design decisions:
--   * Both join tables use ON DELETE CASCADE on both FK sides — a deliberate
--     exception to ADR-011's RESTRICT-everywhere default, same pattern as
--     MAR-016's collection_items and MAR-019's media_item_genres. If a
--     media_item is deleted, its cast/crew credits are meaningless. If a
--     person row is deleted (unlikely outside admin ops), credits referencing
--     them are meaningless too.
--   * No UNIQUE on people(name) — different people can share the same name
--     (e.g. two actors named "John Smith"). Dedup is left to provider-level
--     identity matching (provider_id field).
--   * UNIQUE(media_item_id, person_id, character_name) on media_item_cast —
--     prevents the same person being credited as the same character twice on
--     the same item. A person playing multiple characters in the same item
--     is allowed (different character_name). NULL character_name rows are
--     treated as distinct per SQLite's NULL handling in UNIQUE.
--   * UNIQUE(media_item_id, person_id, job) on media_item_crew — prevents
--     the same person being credited with the same job twice on the same item.
--   * billing_order on media_item_cast is a simple integer for display
--     ordering — no constraints beyond being non-negative.
--   * Cast/crew attach at the media_item_id level uniformly (same convention
--     as MAR-019 genres).
--   * No provider population — deferred to MAR-024.

CREATE TABLE IF NOT EXISTS people (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    name          TEXT    NOT NULL,
    provider_id   TEXT,
    headshot_url  TEXT,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS media_item_cast (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    person_id       INTEGER NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    character_name  TEXT,
    billing_order   INTEGER,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, person_id, character_name)
);

CREATE TABLE IF NOT EXISTS media_item_crew (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    media_item_id   INTEGER NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    person_id       INTEGER NOT NULL REFERENCES people(id) ON DELETE CASCADE,
    job             TEXT    NOT NULL,
    created_at      INTEGER NOT NULL,
    UNIQUE(media_item_id, person_id, job)
);

-- Explicit index on (person_id) for reverse lookups: "find all cast roles
-- for this person". The UNIQUE index has media_item_id as leftmost column.
CREATE INDEX IF NOT EXISTS idx_media_item_cast_person_id ON media_item_cast(person_id);

-- Same for crew: reverse lookup "find all crew roles for this person".
CREATE INDEX IF NOT EXISTS idx_media_item_crew_person_id ON media_item_crew(person_id);
