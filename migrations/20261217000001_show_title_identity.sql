-- MAR-261: durable, Unicode-aware TV show title identity.
--
-- `normalize_name` is implemented in Rust (`mariner_types::normalize_name`) and
-- stored in `tv_shows.title_key`; write and lookup both compare this column, so
-- SQLite's ASCII-only `LOWER()` no longer causes duplicate rows for non-ASCII
-- titles such as "Élite" vs "élite".
--
-- `title_key` is nullable for pre-existing rows (no data repair/backfill by
-- decision); every new insert supplies it. SQLite UNIQUE ignores NULLs.
-- Replaces the old non-unique `LOWER(title)` index, which was only ever used
-- by the broken lookup path.

ALTER TABLE tv_shows ADD COLUMN title_key TEXT;

DROP INDEX IF EXISTS idx_tv_shows_title_lower_lib;

CREATE UNIQUE INDEX idx_tv_shows_library_title_key
    ON tv_shows(library_id, title_key);
