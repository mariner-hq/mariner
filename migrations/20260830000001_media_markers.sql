-- MAR-045 — media markers (chapters / intro / credits).
-- Platform primitive: kind='chapter' rows also serve MAR-070 (chapter jump).
-- Derived data, CASCADE on item delete (same as technical info / trickplay).

CREATE TABLE IF NOT EXISTS media_markers (
    id                     TEXT PRIMARY KEY NOT NULL,
    media_item_id          TEXT NOT NULL REFERENCES media_items(id) ON DELETE CASCADE,
    kind                   TEXT NOT NULL CHECK (kind IN ('chapter', 'intro', 'credits')),
    start_seconds          REAL NOT NULL CHECK (start_seconds >= 0),
    end_seconds            REAL CHECK (end_seconds IS NULL
                                       OR end_seconds > start_seconds),
    -- Skip markers are intervals: an intro/credits without an end has no
    -- skip target (D-4). Chapters may be point markers.
    source                 TEXT NOT NULL CHECK (source IN ('embedded', 'detection', 'manual')),
    confidence             REAL CHECK (confidence IS NULL OR (confidence >= 0.0 AND confidence <= 1.0)),
    -- Provenance for classified embedded chapters (D-3).
    derived_from_chapter_id TEXT REFERENCES media_markers(id) ON DELETE CASCADE,
    created_at             INTEGER NOT NULL,
    updated_at             INTEGER NOT NULL
);

-- Source in the key: embedded and detection rows legitimately coexist for the
-- same (item, kind, start) when detection lands on the same second as a
-- chapter (D-2 layering). Still dedupes accidental duplicates within one
-- replace call. Leftmost columns cover (item, kind) and (item, kind, source)
-- lookups — no second index (SQLite implicit index rule).
CREATE UNIQUE INDEX IF NOT EXISTS idx_media_markers_item_kind_source_start
    ON media_markers(media_item_id, kind, source, start_seconds);
