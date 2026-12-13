-- Mariner 0.1.0 schema, entity `themes`.
--
-- Imported themes and the single-row table recording which one is active.
--
-- This is one of the ordered per-entity 0.1.0 migrations (order and entity map
-- in migrations/README.md). It is the entity's current, final shape -- not an
-- incremental step -- and carries no data migration.
--
-- Objects in this file:
--   * themes
--   * theme_state
--
-- Guarded by scripts/check-migration-schema.sh against
-- scripts/schema/applied.schema.

CREATE TABLE themes (
    id            TEXT PRIMARY KEY NOT NULL,
    manifest_json TEXT NOT NULL,
    created_at    INTEGER NOT NULL,
    updated_at    INTEGER NOT NULL
);

CREATE TABLE theme_state (
    id              TEXT PRIMARY KEY NOT NULL,
    active_theme_id TEXT NOT NULL,
    updated_at      INTEGER NOT NULL,
    enabled         INTEGER NOT NULL DEFAULT 1
);
