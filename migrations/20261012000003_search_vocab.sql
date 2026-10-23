-- Fuzzy-suggestion vocabulary view over the full-text index (ADR-081).
--
-- `fts5vocab` exposes one row per indexed term; the scarce-result fuzzy
-- fallback scans it bounded by term length and shared character bigrams, then
-- reranks candidates by Damerau-Levenshtein distance in Rust. It is a live
-- view of `search_index` — nothing to keep in sync.
CREATE VIRTUAL TABLE IF NOT EXISTS search_vocab USING fts5vocab(search_index, 'row');
