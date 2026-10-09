# ADR-070: One compound browse-query engine behind every listing
Every media listing — library, genre, person, collection, favorites, and the
global "all" scope — runs through one query primitive instead of per-endpoint
`sort` enums and hand-written `WHERE` fragments.

- **Vocabulary lives in `crates/core/src/models/browse_query/`** (wire- and
  HTTP-independent): `BrowseScope`, a recursive `FilterNode`
  (`Clause { field, operator, value }` / `Group { conjunction, children }`),
  ordered `SortKey`s, and typed `FilterValue`s. Smart playlists reuse the same
  types as their stored rule shape.
- **One predicate drives the page and its total.** The compiler emits one
  items ∪ shows `UNION ALL`; both branches select the same sort columns under
  `sort_N` aliases, and the union is wrapped in a subquery so
  `ORDER BY sort_N IS NULL, sort_N <dir>` works (SQLite does not resolve output
  aliases inside ORDER BY expressions). `browse_matches` and
  `count_browse_matches` share that predicate, so a card's count can never
  disagree with the list it heads.
- **Episodes never surface.** A show matches through its episodes (genre tags,
  cast/crew) and rolls up. Favorites are the deliberate exception: ADR-066
  keeps them a flat, file-level `ItemResponse` list, so they get a separate
  flat path (`browse_favorite_matches`) over `media_items` including episodes.
- **Effective metadata drives sort and filter.** Expressions `COALESCE` the
  `metadata_overrides` row onto the provider column for the overridable fields
  (title, year, runtime), with the joins added only when the query touches
  them — a manual edit sorts and filters as the detail page shows it, not as
  the stale provider row read.
- **Viewer scope is structural.** `Viewer { user_id, is_admin, restriction,
  allowed_libraries }` (services) is the service-layer shape; repositories
  still take the two query-layer filters separately. Gating is part of the
  compiler, not a post-filter, so hidden content never reaches a count.
- **Transport: `POST /api/v1/browse`** (entries →
  `PaginatedLibraryItemsResponse`) and `POST /api/v1/browse/favorites` (flat →
  `PaginatedItemsResponse`). A recursive filter tree and an ordered sort list
  do not map onto flat query params, and a JSON-in-a-param DSL is worse for
  OpenAPI and the generated client. Sort tokens are `field_direction`
  (`rating_desc`, `title_asc`, …), rejected with 422 when unknown; the
  frontend keeps the same state in the URL (ADR-040) and serializes it into the
  body.
- **Technical/probe-dependent filters are out of scope.** `media_technical_info`
  is populated lazily, so a resolution/codec/HDR filter would silently drop
  unprobed items; the affordance is not worth the false negatives. So is a
  random sort.
- **People are their own listing.** `GET /api/v1/people` gained `sort`
  (`credits` / `name` / `recent`) + `direction` over the shared
  distinct-title credit CTE; people are not entries and do not pretend to be a
  `BrowseScope`.
- **A smart playlist is a saved `BrowseQuery`.** `rules` stores the
  `FilterNode` tree and `sorts` the ordered token list; evaluation goes through
  `BrowseService::query_entries`, so a playlist and a live browse can express
  the same query and its count comes from the same predicate. The engine's
  `AddedWithinDays` (sliding window against a caller-supplied clock) and
  `Watched` (viewer-scoped completed playback) exist for exactly this, which is
  why `BrowseParams` carries `viewer` + `now`. Playlists are owner-private:
  non-owners get the same 404 as a missing playlist, admins may manage any.
- **Genre cards borrow deterministic art.** `representative_artwork` picks one
  visible poster-bearing entry per genre with a window function over a stable
  `ORDER BY substr(id, -12)` — the UUID tail, so the pick is a pure function of
  the row id rather than of insertion order — scoped by the same
  library/rating filters as the count: stable across reloads, arbitrary rather
  than first/newest, and never art from a library the viewer cannot see.
- **The engine replaced the legacy paths; they are deleted, not wrapped.**
  Every per-surface listing repository and endpoint that hand-rolled its own
  `WHERE`/`ORDER BY` is gone: `media_item::{genre_matches, person_matches,
  find_by_library_id_paginated, LibraryItemSort}`, `tv_show::find_by_library_id_paginated`,
  `collection::{find_mixed_by_collection_id_paginated, count_item(s)_by_collection_id(s)}`,
  and the `GET /libraries/{id}/movies`, `GET /libraries/{id}/shows` endpoints.
  `BrowseService` keeps the thin scope adapters (`list_library_entries`,
  `list_genre_items`, `list_person_items`, `list_items`, `query_favorites`) over
  the one compiler. Likewise collections lost manual ordering
  (`position`, `reorder_items`, `PUT /collections/{id}/items/order`) — the
  engine owns ordering, and no client consumed it — and `GET /api/v1/favorites`
  survives only as a thin adapter over the same viewer-gated flat path, so the
  favorites rail, the favorites page, and the endpoint can never disagree about
  what a viewer may see.
- **The frontend mirrors the vocabulary once**, in the shared directories
  rather than a feature folder: `components/browse/` (`BrowseToolbar`, the
  field-agnostic multi-key `SortMenu`, `FilterSheet`, `FilterChips`,
  `ViewToggle`), `hooks/use-browse.ts` (`useBrowseEntries` /
  `useBrowseFavorites`), and `lib/browse-model.ts` + `lib/browse-search.ts` +
  `lib/people-sort.ts` (vocabulary, `FilterNode` compiler, URL schema). It owns
  no route, so it is infrastructure every listing page consumes — not a feature
  in the ADR-065 sense (feature folders have their provider/route at the root).
  Pages pass their own heading; the controls cannot drift between surfaces.
- **URL state is state only, and it is readable.** A clause is one param named
  `field_operator` carrying its payload — `/library?genre_in=<id>&year_gte=2010`
  — never a JSON blob, a React identity, or chip text (labels are derived at
  render; genre names come from the genre list, not the URL). A filtered
  listing is therefore shareable and hand-editable. `validateSearch` decodes
  and rejects per field (ADR-057), and `lib/search-serialization.ts` replaces
  the router's JSON pair, which coerced `q=123` into a number and quoted
  `year_gte=2010` into `%222010%22`. Each browse route declares
  `stripSearchParams` with its defaults, so a navigation writes only what the
  user touched: adding one filter must not drag `sort`, `view`, and `library`
  into the address bar (ADR-040/057). Each clause keeps a per-instance `id` for
  keys and removal, and the live controls upsert on `field_operator` — a shared
  id is what made editing one playlist rule edit its twin.
- **A list never arms a loading state that replaces the page.** The header and
  toolbar stay mounted while the grid refetches (the accumulator reset), or an
  open popover would close on every filter click — unusable for a
  multi-decision control like a year range.
- **A field offers the criterion that means what users expect.** The builder's
  numeric fields expose inclusive bounds only (`at least` / `at most`), list
  fields membership only, and fixed-criterion fields no operator control —
  `year > 2000` vs `year >= 2000` is not a choice anyone should have to make.
  The API still validates the full vocabulary (`validate_clause`), so a
  hand-written body cannot smuggle in a nonsensical pair.

A per-endpoint `sort` enum can't express compound filters or tiebreakers, and
copying the items ∪ shows predicate into six repositories guarantees the counts
drift from the listings. One compiler makes the count, the ordering, and the
gating a single fact.

**Amendment (2026-10-04):** the browse vocabulary and compiler now live in
`crates/db/src/models/browse_query/` (`mariner-db`), not `crates/core/src/models/`
(ADR-073).

**Amendment (2026-10-09):** the sort/filter vocabulary gains the normalized
score dimensions from ADR-076 — `SortField::MarinerScore`/`MarinerPopularity`,
`FilterField::MarinerScore`, and `FilterField::ProviderScore` carrying a
structured `FilterValue::ProviderScore { provider, metric, threshold }`. The
legacy `SortField::Popularity` token aliases to `MarinerPopularity`. Global
search is explicitly **not** a `BrowseQuery`: it ranks heterogeneous items +
shows + people and gets its own FTS5 path (ADR-077), sharing only
`hydrate_union_entries` for its structured results.
