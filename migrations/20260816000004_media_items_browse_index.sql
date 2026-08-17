-- Composite browse index for the library-items query path (ADR-009 pass,
-- 2026-08-16): `find_by_library_id_paginated` with `sort=added` filters on
-- `library_id` and orders by `created_at DESC, id DESC`; without a composite,
-- every page re-sorts the whole library in a temp b-tree and deep
-- `LIMIT/OFFSET` pages walk-and-discard rows.
--
-- Measured on a scratch DB (500k items in one library, sqlite3 CLI):
--   `OFFSET 9600` page:   0.21 s before → 0.00 s after
--   keyset predicate:     0.10 s before → 0.00 s after
-- The index also enables the keyset-cursor pagination rewrite (deferred —
-- see docs/benchmarks.md "Composite browse index").
CREATE INDEX idx_media_items_browse
    ON media_items(library_id, created_at);
