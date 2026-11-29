---
id: 081
title: "Local full-text search — SQLite FTS5 with a fuzzy fallback"
area: backend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/api/src/routes/catalog/item/search.rs
---

# ADR-081: Local full-text search — SQLite FTS5 with a fuzzy fallback

## Rule

Global search is the one content surface that is not a listing predicate: it
spans non-episode items, TV shows, and people, and it must *rank* rather than
sort. Today it is `LIKE '%query%'` repeated across three predicates
(`crates/db/src/models/media_item/repo/search.rs:31-217`) ordered
alphabetically by title, so "incept" only ever matches as a raw substring and
typos find nothing. ADR-070 deliberately left search on its own path (it is not
a `BrowseQuery`), and `docs/architecture.md:1565` records FTS5 as deferred.
This ADR removes the deferral.

- **FTS5 is available, verified.** The bundled SQLite is 3.46.0 with
  `-DSQLITE_ENABLE_FTS5` (`libsqlite3-sys 0.30.1` `build.rs:129`), and the
  spike confirmed `unicode61 remove_diacritics 2`, prefix queries, and `bm25`
  ranking through the same engine sqlx uses.
- **One standalone index, triggers keep it exact.** A regular (content-storing)
  FTS5 table over effective (override-aware) non-episode item titles/overviews
  and show titles/overviews, with `entity_type` / `entity_id` / `library_id`
  stored `UNINDEXED`. `AFTER INSERT/UPDATE/DELETE` triggers on `media_metadata`,
  `tv_shows`, and `metadata_overrides` keep it in sync inside the WriteActor's
  serialized writes — no raw write outside the actor. Each FTS row is addressed
  by its integer `rowid` through a `search_index_rows` map, so a sync delete
  seeks the row instead of scanning the whole FTS index (enrichment upserts
  `media_metadata` on the hot path). The index is built by the migration's
  initial `INSERT`; there is no separate rebuild entry point. External-content
  FTS5 is rejected because the content tables carry UUID TEXT primary keys, so
  the rowid mapping would be an extra indirection with no benefit. Episodes are
  not indexed (the items branch requires `season_id IS NULL`, and shows match
  episode titles via the existing `LIKE`), and people are not indexed (no
  production predicate queries `entity_type='person'`, so those rows were
  write-only bloat — people search remains the credit-gated `LIKE` path).
- **As-you-type ranking.** The query is tokenized, quoted for safety, and the
  final token gets a `*` prefix, so partial typing and multi-word queries work.
  Results rank by `bm25(fts)` with weights favouring title over overview over
  credits; a stable id tiebreak follows. The live palette keeps its 300 ms
  debounce.
- **Gating is part of the predicate, not a post-filter.** The `MATCH` join
  still carries the viewer's library grants and content-rating ceiling, so a
  hidden item never reaches the list *or* its total (the same "page and count
  cannot drift" rule as ADR-070). People remain capped and ordered by visible
  credit count.
- **Fuzzy is a scarce-result fallback, never the primary path.** When the
  ranked result set is below a threshold, a fuzzy pass runs on the query's
  tokens: for each token long enough to carry signal (never a stopword, and
  never a token that is itself a vocabulary term — a real word is not a typo),
  candidate terms are pulled from `search_vocab` — an `fts5vocab` view over
  `search_index` (a live view of the index, nothing to keep in sync) — bounded
  by term length and kept when they share a character bigram with the typo
  (bigram overlap survives transpositions — the spike showed
  `aavtra`/`avatar` share the `av` bigram). Bigram filtering and reranking by
  Damerau-Levenshtein distance are pure-Rust; there is no bigram index, and the
  candidate set is capped. The best token correction is rewritten **in place**,
  preserving the rest of the phrase (`can't copkmlain` → `can't complain`), and
  becomes a **"Did you mean"** suggestion whose matches are returned, but only
  when the corrected query matches content the requesting viewer may see, so a
  near-miss typo cannot reveal a restricted title. The query is bounded at the
  request boundary. The
  spike proved `trigram` cannot do this (`aavtra` and `avatar` share no
  trigram), so trigram is used at most as a substring accelerator, never as the
  fuzzy mechanism. The fallback is pure-Rust and in-repo; a heavyweight search
  engine (tantivy) is rejected under ADR-062 because SQLite already ships FTS5.
  If the benchmark shows the fallback cannot meet the efficiency bar, it is
  dropped without disturbing the FTS5 backbone — it is an enhancement, not a
  dependency.
- **Not part of the browse engine.** Search returns ranked heterogeneous
  results (items + shows + people) and a suggestion, so it stays its own
  service and endpoint. The shared `hydrate_union_entries` continues to turn
  matches into structured `LibraryItem`s, so the wire shape does not change
  beyond ordering and the new suggestion field.

## Enforcement

- `crates/api/src/routes/catalog/item/search.rs` — the tests that prove this decision.
