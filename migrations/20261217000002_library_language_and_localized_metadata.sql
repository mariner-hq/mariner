-- MAR-264 / MAR-221 / MAR-222: per-library content language, localized
-- metadata fields, and alternate/translated titles.
--
-- `libraries.language` is the library's content/matching language (normalized
-- ISO 639-1 base code, e.g. "ar"). NULL means inherit the server-wide
-- `[enrichment].metadata_language` fallback.
--
-- `metadata_translations` stores one localized value per
-- (entity, field, language) cell for every provider-supported language
-- (en/ar/de/es/fr/pt). It is display-only data; identity/matching never reads
-- it. Polymorphic entity_id mirrors the provider_ids/provider_scores registry
-- pattern (no SQL FK; WriteActor delete handlers clean it up).
--
-- `alternate_titles` stores many alternate/translated/transliterated titles per
-- entity, keyed by source + language, and powers local cross-script search via
-- `normalized_title` (computed with the shared Rust normalizer).

ALTER TABLE libraries ADD COLUMN language TEXT;

CREATE TABLE metadata_translations (
    entity_type TEXT NOT NULL CHECK (entity_type IN ('movie', 'show', 'season', 'episode')),
    entity_id   TEXT NOT NULL,
    language    TEXT NOT NULL,
    field       TEXT NOT NULL CHECK (field IN ('title', 'name', 'overview', 'tagline')),
    value       TEXT NOT NULL,
    normalized_value TEXT NOT NULL,
    source      TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    updated_at  INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id, language, field)
);

CREATE INDEX idx_metadata_translations_entity
    ON metadata_translations(entity_type, entity_id);

CREATE TABLE alternate_titles (
    entity_type      TEXT NOT NULL CHECK (entity_type IN ('movie', 'show')),
    entity_id        TEXT NOT NULL,
    source           TEXT NOT NULL,
    language         TEXT NOT NULL,
    title            TEXT NOT NULL,
    normalized_title TEXT NOT NULL,
    created_at       INTEGER NOT NULL,
    updated_at       INTEGER NOT NULL,
    PRIMARY KEY (entity_type, entity_id, source, language, normalized_title)
);

CREATE INDEX idx_alternate_titles_entity
    ON alternate_titles(entity_type, entity_id);

CREATE INDEX idx_alternate_titles_normalized_title
    ON alternate_titles(normalized_title);
