---
id: 070
title: "One compound browse-query engine behind every listing"
area: backend
date: 2026-10-04
status: amended
enforced_by:
  - crates/db/src/models/browse_query/tests.rs
---

# ADR-070: One compound browse-query engine behind every listing

## Rule

Every media listing — library, genre, person, collection, favorites, global —
runs through **one query engine**. A per-endpoint `sort` enum cannot express
compound filters; copied predicates make counts drift from the listings.

- **Vocabulary:** `BrowseScope`, recursive `FilterNode` (`Clause` / `Group`),
  ordered `SortKey`s, typed `FilterValue`s in
  `crates/db/src/models/browse_query/`. Smart playlists store the same types.
- **One predicate drives the page and its total.** The compiler emits one
  items ∪ shows `UNION ALL` with shared `sort_N` aliases; `browse_matches` and
  `count_browse_matches` share it, so counts can never disagree.
- **Episodes never surface.** A show matches through its episodes and rolls
  up. Favorites are the deliberate exception: ADR-066 keeps them a flat
  file-level list over `media_items` (episodes included).
- **Effective metadata drives sort/filter.** `COALESCE` the
  `metadata_overrides` row onto provider columns, adding joins only when the
  query touches them.
- **Pagination is keyset-first.** Pages are ordered by
  `(sort value, result_kind, result_id)` — a total order even under ties. A
  single-key sort on a row-local field mints an opaque `next_cursor` (sort
  token + typed value + kind + id); the next request seeks past it (`>` ASC,
  `<` DESC, NULLs last) with each union branch capped at one page, so a later
  page never sorts the whole union. `offset` stays the fallback for multi-key
  and per-show aggregate sorts (`size`, `episode_count`, `season_count`), which
  never mint a cursor. A malformed or sort-mismatched cursor is a 422.
- **Viewer scope is structural.** `Viewer { user_id, is_admin, restriction,
  allowed_libraries }` participates in the compiler, never as a post-filter;
  hidden content never reaches a count.
- **Transport:** `POST /api/v1/browse` (entries) and
  `POST /api/v1/browse/favorites` (flat). Sort tokens are `field_direction`
  (`rating_desc`); unknown tokens are 422. The frontend keeps the same state in
  the URL (ADR-040) and serializes the body.
- **Out of scope:** probe-dependent filters (resolution/codec/HDR) and random
  sort — unprobed items would silently disappear.
- **People are their own listing.** `GET /api/v1/people` has
  `sort` (`credits`/`name`/`recent`) + `direction`; people are not
  `BrowseScope` entries.
- **A smart playlist is a saved `BrowseQuery`.** `rules` is the `FilterNode`,
  `sorts` the token list; evaluation goes through
  `BrowseService::query_entries`, so playlist and live browse share one
  predicate. Playlists are owner-private (admins may manage any).
- **Genre art is deterministic.** Pick one visible poster-bearing entry per
  genre with a window function over `ORDER BY substr(id, -12)` (UUID tail),
  under the same library/rating filters as the count.
- **Legacy paths are deleted, not wrapped.** No per-surface listing
  repositories, no `GET /libraries/{id}/movies|shows`, no manual collection
  ordering, no `LibraryItemSort`. `BrowseService` keeps thin scope adapters
  (`list_library_entries`, `list_genre_items`, `list_person_items`,
  `list_items`, `query_favorites`) over the one engine.
- **The frontend mirrors the vocabulary once** in shared directories:
  `components/browse/`, `hooks/use-browse.ts`, `lib/browse-model.ts`,
  `lib/browse-search.ts`, `lib/people-sort.ts`. It owns no route, so every
  listing consumes it and controls cannot drift between surfaces.
- **URL state is readable and minimal.** One param per clause
  (`?genre_in=<id>&year_gte=2010`), never a JSON blob. `validateSearch` decodes
  and rejects per field (ADR-057); each route strips defaults so a filter click
  writes only what the user touched.
- **A list never replaces the page with a loading state.** Header/toolbar stay
  mounted while the grid refetches, or an open popover closes on every click.
- **Offer the criterion users expect.** Inclusive numeric bounds, membership
  for lists, no operator control for fixed criteria. The API still validates
  the full vocabulary, so a hand-written body cannot smuggle in nonsense.

## Enforcement

- `crates/db/src/models/browse_query/tests.rs` — the tests that prove this decision.
## Amendments

- 2026-10-04 — vocabulary/compiler moved to `mariner-db`.
- 2026-10-09 — Mariner-score sort/filter dimensions (ADR-080); global search
  stays a separate FTS5 path (ADR-081), sharing only `hydrate_union_entries`.
- 2026-11-29 — keyset/cursor pagination (P2); the rule above plus the
  `idx_tv_shows_browse (library_id, created_at)` index for `added` sorts.
