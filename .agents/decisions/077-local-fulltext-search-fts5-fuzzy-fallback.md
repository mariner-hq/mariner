# ADR-077: Local full-text search — SQLite FTS5 with a fuzzy fallback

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
  FTS5 table over effective titles, overviews, and person names, with
  `entity_type` / `entity_id` / `library_id` stored `UNINDEXED`.
  `AFTER INSERT/UPDATE/DELETE` triggers on `media_metadata`, `tv_shows`, and
  `people` (and the credit join tables for the denormalized credit text) keep
  it in sync inside the WriteActor's serialized writes — no raw write outside
  the actor. A `rebuild` routine covers recovery and tests. External-content
  FTS5 is rejected because the content tables carry UUID TEXT primary keys, so
  the rowid mapping would be an extra indirection with no benefit.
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
  ranked result set is below a threshold, a fuzzy pass runs on the token:
  candidate terms are pulled from a character-bigram index (bigram overlap
  survives transpositions — the spike showed `aavtra`/`avatar` share the `av`
  bigram), then reranked by Damerau-Levenshtein distance. The top candidate
  becomes a **"Did you mean"** suggestion and its matches are appended. The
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

`LIKE '%q%'` cannot use an index, cannot rank, and cannot forgive a typo, and
three copies of it guarantee the count and the list drift. One FTS5 predicate
with bm25 and an optional fuzzy tail gives relevance and typo tolerance while
staying entirely inside the database the project already ships.

**Amendment (2026-10-09):** the sweep hardened the shipped shape to match these
words. (1) Sync triggers address each FTS row by its integer `rowid` through a
`search_index_rows` map instead of deleting by the UNINDEXED `entity_type`/
`entity_id` payload columns, which scanned the whole FTS index on every source
write (enrichment is on the hot path). (2) The index stores the **effective**
(override-aware) title/overview, with triggers on `metadata_overrides`, so a
manually edited title is searchable. (3) Person rows are **not** indexed: no
production predicate queried `entity_type='person'`, and people search remains
the credit-gated `LIKE` path, so the write-only rows were removed. (4) Episode
metadata is not indexed (episodes never surface; shows match episode titles via
the existing `LIKE`). (5) The fuzzy fallback's suggestion is only surfaced when
the corrected term matches content the requesting viewer may see, so a near-miss
typo cannot reveal a restricted title. (6) The query is bounded at the request
boundary and the fuzzy candidate set is capped.
