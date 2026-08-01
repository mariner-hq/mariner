# Codebase Context

Last updated: 2026-08-01

## Current state

Cargo workspace, four member crates:

```
crates/core/       — package `mariner-core`, config, domain models, scanner,
                     metadata providers (TMDb, TVDb, MusicBrainz), NFO I/O
crates/api/        — Axum HTTP layer: router, handlers, DTOs, error mapping,
                     OpenAPI spec, CORS + tracing middleware
crates/mariner/    — binary crate, opens SQLite DB, applies migrations on startup
crates/mariner-bench/— bench harness, 127k files/sec throughput (6 193 files / 48ms)
```

**ADR-020 enforcement state (2026-07-31):** Param structs exist only for
functions genuinely beyond the ADR's 3-param guideline (e.g. `ScanLibraryParams`,
`SearchByTitle`, `FindPaginated`, scanner internals). The over-strict conversions
from commit `8a634a6` (10 structs on 3-param functions: `FindByPathAndLibrary`,
`MarkMissing`, `MarkMissingBatch`, `CountSearchByTitle`, `FindOverride`,
`ClearOverride`, `DeleteOverrideParams`, `UpdateCollectionName`,
`RemoveCollectionItem`, `ReorderItems`) were reverted. Remaining param structs at
the 4-param borderline (`UpdateLibrary`, `UpdateUser`, `UpdateOverrideParams`,
`ApplyOverride`, `UpdateItemPosition`, `UpdateSizeMtime`, `UpsertMetadata`,
`PaginatedItemsParams`, provider test configs) are kept. See
`docs/adr-compliance-plan.md` for the full ADR-021–027 roadmap.

**ADR-024 state (2026-07-31):** Entity IDs are newtype wrappers in
`crates/core/src/domain.rs` (exported from `mariner_core`): `LibraryId`,
`ItemId`, `UserId`, `CollectionId`, `GenreId`, `PersonId`, `ShowId`,
`SeasonId`, `ArtistId`, `AlbumId`. Each is a `Copy` wrapper over `i64` with
`From<i64>` / `Display` / `as_i64()` and sqlx Type/Encode/Decode impls
(defined via the `id_type!` macro). Every model struct, repository signature,
scanner path, and API handler now uses them; DTOs stay `i64` and convert at
the boundary via `as_i64()`. Deliberately NOT newtyped: join-row PKs
(`CollectionItem.id`, `MediaItemGenre.id`, `MediaItemCast.id`,
`MediaItemCrew.id`) and table PKs without domain meaning (`MediaMetadata.id`,
`MetadataOverride.id`).

**Service layer (ADR-021/022/027, 2026-07-31):** New `crates/core/src/services/`
module — application services between HTTP handlers and repositories:
`BrowseService` (paginated item listing by library/genre/person + single-item
detail, with batch metadata/genre/cast/crew enrichment; returns
`PaginatedItemsResult`/`EnrichedItem`), `LibraryService`, `GenreService`,
`PersonService` (each with a `*WithCount` result), `SearchService` (empty-query
short-circuit moved out of the handler), and `ServiceError` (transparently
wraps `ModelError`). `AppState` now holds one service per capability
(`AppState::new(pool)`); handlers extract the single service they need via
`FromRef` and map results to DTOs (`ItemResponse::from_enriched`,
`PaginatedItemsResponse::from_result`). No handler coordinates repositories
anymore — ADR-022 satisfied. The old duplicated batch-enrichment loop and
`item_with_metadata` helper are gone. Scanner lives in its own `scanner/`
directory (separate from `services/` — it is a single capability that predates
the service layer pattern; its service struct is named `ScannerService`
for ADR-023 consistency).
Core's tokio dependency gained the `macros` feature for `try_join!`.

**Technical probing (MAR-021, 2026-07-31):** New `crates/core/src/probe.rs` —
`probe_file(path)` shells out to `ffprobe` with explicit argument vectors (no
shell string interpolation — same command-construction rule MAR-028's ffmpeg
pipeline commits to) and parses its `-show_format -show_streams` JSON into
`ProbedTechnicalInfo` (container, primary video/audio codec + resolution,
fractional duration, per-track audio/subtitle lists). The executable path is
injectable via `probe_file_with_ffprobe` so tests stub the binary — a real one
isn't practical in CI. `models/technical_info/` (ADR-023 facade) stores the
result across `media_technical_info` + `media_audio_tracks` +
`media_subtitle_tracks` via `store_probe_result` (summary upsert + track
replacement, single transaction). **`ffprobe` becomes a required host
dependency from this task on**, and probing deliberately does NOT run inline
during scans (see the MAR-021 design decision) — it runs as a batched step of
MAR-024's enrichment pipeline. No service/API consumer yet: the repo
functions are `pub(crate)` until MAR-024 calls them (ADR-023).

**Module encapsulation (ADR-023, 2026-07-31):** Every model is now a
subdirectory with the plan's primary facade structure — `models/<name>/`
with `mod.rs` (facade: `mod model; mod repo; pub use model::*;` + cfg'd
repo re-export + the `#[cfg(test)] mod tests`), `model.rs` (data types
only), and `repo.rs` (repository functions). The repo layer is
crate-internal: `pub(crate) use repo::*` in production (API crate cannot
import repos; services are the only path) and `pub use repo::*` when the
`test-utils` feature is on (ADR-018 — the api/bench/mariner test builds
re-open them; mariner and mariner-bench Cargo.tomls enable the feature
accordingly). Types re-exported by `models/mod.rs` stay public in
`model.rs`; private helpers (e.g. `validate_override_value`,
`build_effective`, `GenreJoin`, `BATCH_CHUNK_SIZE`) live in `repo.rs`.
The scanner became a directory too: `scanner/mod.rs` (facade re-exporting
`ScannerService`/`ScanError`/`ScanReport`/`ScanIssue`), `scanner/service.rs`
(`ScannerService` owns the pool — `scan_library(&self, library, root_path)`;
`ScanLibraryParams` dropped, now 2 params per ADR-020), and
`scanner/walker.rs` (private walk internals: `walk_directory`,
`handle_entry`/`handle_file`, `ScannedFile`). Bench updated to
`ScannerService::new(pool.clone()).scan_library(...)`.

**Constructors (ADR-026, 2026-07-31):** The creation-input types
`NewMediaItem`, `NewMediaMetadata`, `NewCollection` have private fields +
`pub(crate)` accessors (repo layers bind through them) and builders
(`NewMediaItem::builder()` etc.) whose `build()` requires every non-optional
field and rejects empty `path`/`title`/`name` via `ModelError::InvalidModel`
(API maps it to 422). `EffectiveMetadata` and `MediaMetadata` also expose
builders; their fields stay `pub` (computed read model / DB row snapshot
respectively — no app-side construction of invalid values is possible).
`build_effective` (metadata_override repo) and the scanner's insert path are
the production builder call sites; all ~80 test literals were converted to
builder chains. `collection::insert` now binds its own `updated_at` (was
reusing `created_at`). No builders for join-row inputs (`NewCollectionItem`,
`NewMediaItemGenre/Cast/Crew`) or `UpdateMediaMetadata`/`*Params` plumbing.

**Domain events (ADR-025, 2026-07-31):** `crates/core/src/events.rs`
(`mariner_core::events`) — `DomainEvent` trait (`Any + Debug + Send + Sync`,
`event_name()` + `as_any()`), `EventSubscriber` trait (`#[async_trait]`,
`interested_in`/`handle`), and `EventBus` (subscribers as `Arc<dyn …>` so the
bus is Clone; `subscribe(impl EventSubscriber)`, `async publish`,
`subscriber_count`). First events: `LibraryScanned` (wired) and
`ItemMetadataUpdated` (defined for MAR-024, nothing publishes it yet).
`ScannerService` owns an `EventBus` (`new(pool)` = empty; `with_event_bus` for
sharing) and publishes `LibraryScanned` after a successful scan — call sites
unchanged. `AppState` gained `events: EventBus`; `AppState::new` registers
`api::events::LoggingSubscriber` (logs every event via tracing; first
consumer proving the plumbing). api crate gained `async-trait` dependency.

**Review skill (2026-07-31):** `.agents/skills/nour-review/SKILL.md` gained a
sixth, binary criterion — ADR Compliance (Yes/No). Reviews verify changes
against every ADR in `.agent/decisions.md` (Phase 4 step 5); a No verdict is a
blocking Must Fix and is a gate, not part of the weighted score.

## Schema design (MAR-003, MAR-005, MAR-006)

**`migrations/20260725000001_initial_schema.sql`:**
- Tables: `libraries`, `media_items`, `media_metadata`, `metadata_overrides`, `users`
- `ON DELETE RESTRICT` everywhere — no silent cascades (ADR-011)
- `UNIQUE(name)` on libraries; `UNIQUE(library_id, path)` on media_items
- Overrides are additive: provider data in `media_metadata`, manual edits in `metadata_overrides`
- Timestamps: Unix epoch seconds, `INTEGER`
- Password hashes: Argon2id, PHC format (hashing logic deferred to MAR-025)
- All inserts use `RETURNING *` — no INSERT + SELECT round-trip

**`migrations/20260726000001_add_missing_since.sql` (MAR-005):**
- `missing_since INTEGER` on `media_items` — NULL = present, timestamp = soft-delete
- Batch operations: `insert_batch`, `update_size_mtime_batch`, `mark_missing_batch`, `clear_missing_batch`

**`migrations/20260726000002_extend_media_metadata.sql` (MAR-006 review):**
- Added `provider_id TEXT`, `release_date TEXT`, `vote_average REAL`, `vote_count INTEGER`
- Genres/cast/crew → deferred

**`migrations/20260730000001_collections.sql` (MAR-016):**
- Tables: `collections` (id, name, owner_user_id → users RESTRICT, created_at, updated_at), `collection_items` (id, collection_id → collections CASCADE, media_item_id → media_items CASCADE, position INTEGER, created_at)
- `collections.owner_user_id` uses `ON DELETE RESTRICT` — consistent with ADR-011's RESTRICT-everywhere default. Deleting a user should not silently orphan or destroy their collections.
- `collection_items.media_item_id` uses `ON DELETE CASCADE` — a deliberate, documented exception to ADR-011. Losing a join-row when a media item is deleted just shrinks a collection by one item; it's not data loss. `collection_items.collection_id` also uses CASCADE — deleting a collection removes membership rows (meaningless without the parent).
- `UNIQUE(collection_id, media_item_id)` prevents duplicate membership.
- `position` is a simple integer for manual ordering; gaps/duplicates handled at application layer.

**`migrations/20260730000002_tv_shows_seasons.sql` (MAR-017):**
- Tables: `tv_shows` (id, library_id → libraries RESTRICT, title, provider_id, provider, created_at, updated_at), `tv_seasons` (id, show_id → tv_shows RESTRICT, season_number, provider_id, created_at, updated_at)
- `media_items` gains `season_id` (→ tv_seasons RESTRICT) and `episode_number` — both NULL for movies/music, populated for TV episodes
- `UNIQUE(show_id, season_number)` on tv_seasons prevents duplicate season numbers within a show
- Partial unique index `idx_media_items_season_episode` on `(season_id, episode_number) WHERE season_id IS NOT NULL` — schema-level guard against two files in the same season claiming the same episode
- `media_items` stays the single source of truth for files — an episode is just a `media_item` with season_id/episode_number populated, reusing all of MAR-004/005's scanning/dedup/change-detection logic

**`migrations/20260730000003_artists_albums.sql` (MAR-018):**
- Tables: `artists` (id, name UNIQUE, provider_id, provider, created_at, updated_at), `albums` (id, artist_id → artists RESTRICT, title, year, provider_id, created_at, updated_at, UNIQUE(artist_id, title))
- `media_items` gains `album_id` (→ albums RESTRICT) and `track_number` — both NULL for movies/TV, populated for music tracks
- **Known simplification:** No disc-number support in v1. Multi-disc albums with colliding track numbers unhandled. No `UNIQUE(album_id, track_number)` constraint — would incorrectly reject multi-disc albums.
- Compilation/various-artists albums unhandled in v1.
- **Index discipline (2026-07-30):** Removed 5 redundant explicit indexes whose column(s) duplicate the leftmost column of a UNIQUE constraint (SQLite's implicit UNIQUE index covers the lookup): `idx_media_items_library_id`, `idx_media_metadata_media_item_id`, `idx_metadata_overrides_media_item_id`, `idx_collection_items_collection_id`, `idx_tv_seasons_show_id`. Added `idx_media_items_missing_since` (on `media_items(missing_since)` in the MAR-005 migration) and `idx_media_items_album_id` (on `media_items(album_id)` in the MAR-018 migration).

**`migrations/20260731000001_genres.sql` (MAR-019):**
- Tables: `genres` (id, name UNIQUE, created_at, updated_at), `media_item_genres` (id, media_item_id → media_items CASCADE, genre_id → genres CASCADE, UNIQUE(media_item_id, genre_id))
- CASCADE on both FKs — deliberate exception to ADR-011's RESTRICT-everywhere default, same pattern as MAR-016's `collection_items`
- Explicit index `idx_media_item_genres_genre_id` on `media_item_genres(genre_id)` — the UNIQUE(media_item_id, genre_id) index does NOT have genre_id as its leftmost column, so a standalone genre_id index is needed for reverse genre→item lookups
- Genres attach at the `media_item_id` level uniformly for both movies and TV. The rejected alternative (genre on `tv_shows.id` for TV + `media_item_id` for movies — a polymorphic join) would branch every genre query on media type. The accepted trade-off is redundancy (show-level genre duplicated across episode rows) for one uniform join path.

**`migrations/20260731000002_cast_crew.sql` (MAR-020):**
- Tables: `people` (id, name, provider_id nullable, headshot_url nullable, created_at, updated_at), `media_item_cast` (id, media_item_id → media_items CASCADE, person_id → people CASCADE, character_name nullable, billing_order, created_at, UNIQUE(media_item_id, person_id, character_name)), `media_item_crew` (id, media_item_id → media_items CASCADE, person_id → people CASCADE, job, created_at, UNIQUE(media_item_id, person_id, job))
- CASCADE on both FK sides in both join tables — same deliberate exception pattern as MAR-016/MAR-019
- No UNIQUE on people(name) — different people can share the same name
- Same person can play multiple characters on the same item (different character_name rows)
- Same person can hold multiple crew roles on the same item (different job rows)
- Explicit indexes `idx_media_item_cast_person_id` and `idx_media_item_crew_person_id` for reverse person→credit lookups
- Cast/crew attach at the `media_item_id` level uniformly, same convention as MAR-019 genres

**`migrations/20260731000003_technical_info.sql` (MAR-021):**
- Tables: `media_technical_info` (1:1 with media_item — `UNIQUE(media_item_id)`, `container`, `video_codec`, `audio_codec`, `resolution_width`, `resolution_height`, `duration_seconds REAL`, `created_at`, `updated_at`), `media_audio_tracks` (`track_index`, `codec`, `language`, `channels`, `UNIQUE(media_item_id, track_index)`), `media_subtitle_tracks` (`track_index`, `codec`, `language`, `UNIQUE(media_item_id, track_index)`)
- CASCADE on all three `media_item_id` FKs — derived data, deliberate exception to ADR-011's RESTRICT-everywhere default, same pattern as MAR-016/019/020 join tables
- Summary columns all nullable (a music file has no video stream; a video may have no audio); `duration_seconds` is REAL (fractional) — whole-second rounding would lose precision for playback/seek math
- Re-probing upserts the summary row (`ON CONFLICT(media_item_id) DO UPDATE`, original `created_at` preserved) and delete-and-reinserts track rows — never duplicates
- No explicit per-table `media_item_id` index — the `UNIQUE(media_item_id, track_index)` indexes already have it as leftmost column (index discipline, 2026-07-30)
- Probing runs as a batched step of MAR-024's enrichment pipeline — never inline during scanning (MAR-021 design decision; ffprobe is now a required host dependency)

**`migrations/20260731000004_user_favorites.sql` (MAR-022):**
- Table: `user_favorites` (id, user_id → users CASCADE, media_item_id → media_items CASCADE, created_at, UNIQUE(user_id, media_item_id))
- **Both FKs CASCADE — deliberately different from `collections.owner_user_id`'s RESTRICT (MAR-016).** A collection has its own identity worth preserving (a name, a curated order) even if its owner is deleted, which is why MAR-016 chose RESTRICT. A favorite is not an independent entity — it's purely a marker with no identity of its own beyond the (user, item) pair — so cascading it away when either side disappears loses nothing worth preserving. Stated explicitly so the difference from collections' FK choice reads as deliberate, not inconsistent.
- Explicit index `idx_user_favorites_media_item_id` on `(media_item_id)` — same reasoning as `idx_collection_items_media_item_id` (MAR-016): the UNIQUE(user_id, media_item_id) implicit index has user_id as its leftmost column, so it doesn't cover media_item_id-only lookups (reverse item→user queries, and the FK check scan when a media_item is deleted).

**`migrations/20260801000001_content_rating.sql` (MAR-023):**
- `media_metadata` gains one nullable column: `content_rating TEXT` (e.g. "PG-13", "TV-MA", "NC-17") — free text, not an enum, since rating systems vary by provider/region
- Values are stored verbatim; cross-provider/region normalization is deliberately unhandled (MAR-034's concern — this task only makes the data storable)
- Content rating is now a **first-class citizen**: `ProviderMetadata.content_rating` (providers populate it), `NewMediaMetadata`/`UpdateMediaMetadata` + builders, `insert`/`update`/`upsert_from_provider` SQL (upsert writes whatever the provider returns, same replace-convention as `vote_average`), `EffectiveMetadata.content_rating` (non-overridable pass-through, like `release_date`), and the API `ItemResponse.content_rating` DTO field. Manual overrides in `metadata_overrides` are untouched — content_rating is deliberately NOT one of `OVERRIDE_FIELDS`
- Provider conventions: **TMDb** — US-first (`iso_3166_1 == "US"`), else first entry; movie certification from `release_dates`, TV rating from `content_ratings` (both lenient — failure yields None, never fails the details fetch). **TVDb** — extended endpoints (`/movies/{id}/extended`, `/series/{id}/extended`) carry `contentRatings`; first non-empty `name` (country-code format unverified, no region preference). **NFO** — Kodi `<mpaa>` element. **MusicBrainz** — no content ratings exist; always `None`

## Metadata providers (`crates/core/src/metadata/`)

**`MetadataProvider` trait** (async_trait, Send + Sync): `search(query, media_type) -> Vec<ProviderSearchResult>`, `fetch_details(provider_id) -> ProviderMetadata`. Provider ID format encodes media type: `tmdb-movie-{id}`, `tvdb-tv-{id}`, `mb-music-{mbid}`.

**StubProvider** — in-memory canned data for testing. Implements `Default`. (7 tests)

**TmdbProvider** (MAR-007) — Bearer token auth via `tmdb_access_token` config field. Shared HTTP client from `http_client.rs` (reqwest, 30s timeout, rustls). Error mapping: 401→ProviderFailure, 404→NotFound, 429→ProviderFailure. `fetch_details` also calls `movie/{id}/release_dates` (movies) or `tv/{id}/content_ratings` (TV) for the content rating — fired concurrently with the details call via `tokio::join!` (the rating call only needs the TMDb ID), both lenient (failure → None). (19 tests, wiremock)

**TvdbProvider** (MAR-008) — Lazy login: POST `/login` with API key, JWT token valid 1 month. Auto-refresh on 401 via `Mutex<Option<String>>`. Config: `tvdb_api_key`. Details fetches use the **extended** endpoints (`/movies/{id}/extended`, `/series/{id}/extended`) — content ratings (`contentRatings`) only exist there. (19 tests, wiremock)

**MusicBrainzProvider** (MAR-009) — No API key required. Strict 1 req/s rate limit (HTTP 503). Custom User-Agent with contact URL per their policy. Albums only (release-groups). No config needed. (13 tests, wiremock)

**Shared HTTP client** (`http_client.rs`): `reqwest::Client` with 30s timeout, rustls TLS, `Mariner/0.1.0` UA. All providers reuse this factory.

**NFO import/export** (`nfo.rs` — MAR-010) — Standalone module, NOT a `MetadataProvider` impl (trait shape doesn't fit sidecar files). Movie NFO only (`<movie>` root). TV episodes deferred. Uses `quick-xml`. Export is standalone — never wired to scanner automatically (ADR-011). Content rating maps to the Kodi `<mpaa>` element. (11 tests)

## Domain models — repository pattern (`crates/core/src/models/`)

Per **ADR-014**: each module owns its struct definition + all typed async functions for that table. No raw SQL outside these files.

| Module | Key structs | Key functions |
|--------|------------|---------------|
| `library.rs` | `Library`, `LibraryType` (Movie/Tv/Music/Other) | `insert`, `find_by_id`, `find_by_name`, `count`, `delete` |
| `media_item.rs` | `MediaItem` (missing_since: Option<i64>, season_id: Option<i64>, episode_number: Option<i64>, album_id: Option<i64>, track_number: Option<i64>), `MediaItemWithLibrary`, `ScanPreload`, `FindByGenrePaginated`, `FindByPersonPaginated` | `insert`, `find_by_id`, `find_with_library_by_id`, `find_by_library_id_paginated`, `count_by_library_id`, `counts_by_library_ids`, `update_size_mtime`, `mark_missing`, `clear_missing`, `link_to_season`, `link_to_album`, `find_by_season_id`, `find_by_show_id`, `find_by_genre_id_paginated`, `find_by_person_id_paginated`, batch variants, **`search_by_title`**, **`count_search_by_title`** |
| `media_metadata.rs` | `MediaMetadata`, `UpdateMediaMetadata` | `insert`, `find_by_media_item_id`, `find_optional_by_media_item_id`, `find_by_media_item_ids`, `upsert_from_provider`, `delete` |
| `metadata_override.rs` | `MetadataOverride`, `EffectiveMetadata` (title + 4 overridable fields + all non-overridable + has_overrides flag) | `apply_override`, `clear_override`, `effective_metadata`, `effective_metadata_batch` |
| `user.rs` | `User` (password_hash: PHC/Argon2id) | `insert`, `find_by_id`, `find_by_username`, `update`, `delete` |
| `collection.rs` | `Collection`, `NewCollection`, `CollectionItem`, `NewCollectionItem` | `insert`, `find_by_id`, `find_by_owner_id`, `update_name`, `delete`, `count_by_owner_id`, `add_item`, `remove_item`, `update_item_position`, `find_items_by_collection_id`, `count_items_by_collection_id`, `reorder_items` |
| `favorite.rs` | `UserFavorite` | `add` (idempotent — a duplicate (user, item) pair returns the existing row via INSERT OR IGNORE, no error), `remove` (idempotent), `list_for_user` (newest first), `is_favorited` |
| `tv_show.rs` | `TvShow`, `NewTvShow` | `insert`, `find_by_id`, `find_by_library_id`, `delete` |
| `tv_season.rs` | `TvSeason`, `NewTvSeason` | `insert`, `find_by_id`, `find_by_show_id`, `delete` |
| `artist.rs` | `Artist`, `NewArtist` | `insert`, `find_by_id`, `find_by_name`, `delete` |
| `album.rs` | `Album`, `NewAlbum` | `insert`, `find_by_id`, `find_by_artist_id`, `delete` |
| `genre.rs` | `Genre`, `NewGenre`, `MediaItemGenre` | `insert`, `find_by_id`, `find_by_name`, `delete`, `tag_item`, `untag_item`, `find_genres_for_item`, `find_item_ids_by_genre`, `count_items_by_genre` |
| `person.rs` | `Person`, `NewPerson`, `MediaItemCast`, `NewMediaItemCast`, `MediaItemCrew`, `NewMediaItemCrew`, `CastWithPerson`, `CrewWithPerson` | `insert`, `find_by_id`, `find_all`, `find_by_name`, `delete`, `credit_as_cast`, `uncredit_cast`, `credit_as_crew`, `uncredit_crew`, `find_cast_for_item`, `find_crew_for_item`, `find_cast_for_items_batch`, `find_crew_for_items_batch`, `count_credits_by_person`, `count_credits_by_people_batch`, `count_items_by_person` |
| `technical_info.rs` | `MediaTechnicalInfo`, `MediaAudioTrack`, `MediaSubtitleTrack` | `store_probe_result`, `find_optional_by_media_item_id`, `find_audio_tracks_by_media_item_id`, `find_subtitle_tracks_by_media_item_id` |

**Override layering rule:** effective = override_value OR provider_value OR NULL, field by field. Provider data is never mutated — verified by `metadata_override_does_not_destroy_provider_values` integration test.

**Validation** (at `apply_override` time): `year`/`runtime` must parse as i64, all values must be non-empty, field_name must be in `OVERRIDE_FIELDS`. Returns `InvalidFieldName` or `InvalidFieldValue` before any DB write.

**Search (MAR-015):** `search_by_title` + `count_search_by_title` — `LIKE '%query%'` substring matching on `media_metadata.title`, optional `libraries.type` filter. Joins through media_metadata + libraries. Paginated. FTS5 explicitly deferred.

## Scanner engine (`crates/core/src/scanner.rs`)

Two-phase: (1) async filesystem walk (tokio::fs, Vec-based iterative DFS, symlink-loop detection), collecting `ScannedFile` structs; (2) batch DB operations — compare against preloaded `HashMap<String, ScanPreload>`, dispatch to `insert_batch` / `update_size_mtime_batch` / `mark_missing_batch` / `clear_missing_batch`. All batch ops in single transactions.

**Hardcoded extension lists per library type:**
- Movie: avi, mkv, mp4, m4v, mov, wmv, flv, webm, mpg, ts, m2ts, iso
- Tv: same as Movie
- Music: mp3, flac, ogg, wma, m4a, aac, wav, opus, aiff, dsf, dff
- Other: all extensions

**ScanReport fields:** files_found, files_inserted, files_skipped, files_updated, files_marked_missing, files_reappeared, issues: Vec\<ScanIssue\>.

**Performance:** 6 193 files in 48ms cold, 44ms incremental. Benchmark binary in `mariner-bench`.

## Configuration system (`crates/core/src/config.rs`)

Three-layer precedence: (1) hardcoded defaults → (2) optional `mariner.toml` → (3) `MARINER_*` env vars (double-underscore nested keys, semicolon list separator).

**Config fields:** server bind/port (default 127.0.0.1:7797), libraries (Vec\<PathBuf\>), database path (default ./data/mariner.db), log_level (Info), tmdb_access_token, tvdb_api_key.

**Error:** `ConfigError` (thiserror): FileNotFound, ParseError, InvalidEnvVar.

**Anti-drift checklist:** (1) TOML placement in `mariner.toml.example` — top-level before `[section]`, section fields inside; (2) env var name in `MARINER_ENV_VARS` constant; (3) `test_example_toml_structure` covers new field.

## API layer (`crates/api/`)

### Router table

| Prefix | Route | Method | Handler | OpenAPI tag |
|---|---|---|---|---|
| `/api/v1` | `/health` | GET | `routes::health::health_check` | `system` |
| `/api/v1` | `/openapi.json` | GET | `routes::openapi::serve_spec` | — |
| `/api/v1` | `/docs` | GET | utoipa-scalar | — |
| `/api/v1` | `/libraries` | GET | `routes::libraries::list_libraries` | `libraries` |
| `/api/v1` | `/libraries/{id}` | GET | `routes::libraries::get_library` | `libraries` |
| `/api/v1` | `/libraries/{id}/items` | GET | `routes::libraries::get_library_items` | `libraries` |
| `/api/v1` | `/genres` | GET | `routes::genres::list_genres` | `genres` |
| `/api/v1` | `/genres/{id}` | GET | `routes::genres::get_genre` | `genres` |
| `/api/v1` | `/genres/{id}/items` | GET | `routes::genres::get_genre_items` | `genres` |
| `/api/v1` | `/people` | GET | `routes::people::list_people` | `people` |
| `/api/v1` | `/people/{id}` | GET | `routes::people::get_person` | `people` |
| `/api/v1` | `/people/{id}/credits` | GET | `routes::people::get_person_credits` | `people` |
| `/api/v1` | `/items/{id}` | GET | `routes::items::get_item` | `items` |
| `/api/v1` | `/search` | GET | `routes::search::global_search` | `search` |

**Middleware:** CORS (permissive) → TraceLayer → routes.

**Shared state:** `AppState { db: SqlitePool }`. `FromRef<AppState> for SqlitePool` allows direct `State(db): State<SqlitePool>` extraction.

**DTOs** (in `routes/dto.rs`, per ADR-017/019): `HealthResponse`, `LibraryResponse::from_library()`, `GenreResponse::from_genre()`, `GenreSummary` (`{id, name}` — lightweight genre reference for item embedding), `CastSummary` (`{id, person_id, name, character_name, headshot_url, billing_order}`), `CrewSummary` (`{id, person_id, name, job, headshot_url}`), `PersonResponse::from_person()`, `ItemResponse::from_item()` + `with_genres()` + `with_cast()` + `with_crew()`, `PaginatedItemsResponse::from_items()`. Handlers call constructors — never hand-roll struct literals.

**Genre embedding in items:** `ItemResponse.genres` is populated via `find_genres_for_items_batch` (one JOIN query per request, no N+1), then mapped to `GenreSummary` during the item loop. The same pattern applies to all item-returning endpoints (libraries, search, genre browse, item detail).

**Cast & crew embedding in items (MAR-020):** `ItemResponse.cast` and `ItemResponse.crew` follow the same batch-fetch pattern as genres — `find_cast_for_items_batch` and `find_crew_for_items_batch` each run a single JOIN query per request. All item-returning endpoints (libraries, search, genre browse, person credits, item detail) include cast and crew when available.

**Pagination:** default limit=20, max=100, min=1, default offset=0. Applied consistently via `clamp_pagination`.

**Search endpoint (MAR-015):** `GET /search?q=&type=&offset=&limit=`. LIKE substring matching. Empty query → 200 with empty list. FTS5 deferred.

### Error-to-HTTP mapping

Every handler returns `Result<Json<T>, ApiError>`. `ApiError` has `From` impls for `ModelError`, `ProviderError`, `ScanError`, `ConfigError` — the `?` operator auto-converts to correct status code + JSON `{"code", "message"}`. 4xx exposes detail; 5xx logs detail, returns generic message. Compile-time exhaustiveness guard on the match.

| Internal error | HTTP status | `code` |
|---|---|---|
| `*NotFound` | 404 | `not_found` |
| `InvalidLibraryType`, `InvalidFieldName`, `InvalidFieldValue` | 422 | `unprocessable_entity` |
| `InvalidCredentials` | 401 | `unauthorized` |
| `AmbiguousMatch` | 409 | `conflict` |
| `ProviderFailure` | 502 | `bad_gateway` |
| `RateLimited` | 429 | `too_many_requests` |
| `DatabaseError`, `FsError`, `Internal` | 500 | `internal_server_error` |

### Dependencies

**api:** axum, tower, tower-http (cors, trace), utoipa + utoipa-scalar, serde/serde_json, sqlx, thiserror, anyhow. **mariner:** tracing, tracing-subscriber (env-filter), tokio (net, time).

## Database lifecycle (`crates/mariner/src/db.rs`)

- `init_pool(path)` — creates parent dirs, opens SQLite, runs migrations, returns pool
- `DbError`: PoolError, MigrationError
- sqlx: `[workspace.dependencies]` at root (`runtime-tokio`, `sqlite`, `derive`). `migrate` + `macros` features only in mariner bin and core dev-deps — never in production core.

## Cross-crate test support

`crates/core/src/test_support.rs` gated behind `test-utils` feature (ADR-018): `test_pool()` (in-memory SQLite + migrations), `now_secs()`. Used by all model test modules + API integration tests via dev-dependency `mariner-core = { features = ["test-utils"] }`.

## Known environment facts

- Rust stable channel, pinned via `rust-toolchain.toml`
- All gates pass: `cargo build/check/fmt/clippy/test --workspace`
- Web framework: Axum (ADR-002); DB: SQLite/sqlx (ADR-003)
- Errors: `thiserror` in core, `anyhow` at api/mariner boundary (ADR-006)
- **Host dependencies: `ffprobe` (MAR-021, required from this task on) — resolved from `PATH`, no config field yet**; ffmpeg will join it at MAR-028
- Licensing: dual MIT/Apache-2.0 (ADR-007)
- Providers: pluggable trait (ADR-005)
- Model provider: DeepSeek (ADR-010)

## Known issues / gotchas

- **Crate name `core` collides with Rust std** — package renamed to `mariner-core`. Avoid `std`, `core`, `alloc`, `proc_macro`, `test` as crate names.
- **Parallel test env-var pollution** — `std::env::set_var` is unsafe in multi-threaded contexts. Tests that set MARINER_ vars serialise through a global `Mutex` (`ENV_LOCK`).
- **Migration path resolution** — `sqlx::migrate::Migrator::new()` resolves relative to `CARGO_MANIFEST_DIR`. The mariner crate is at `crates/mariner/`, so paths traverse `../../migrations/`. Must be replicated if another crate runs migrations directly.
- **sqlx::FromRow + custom enums** — custom enums stored as TEXT (like `LibraryType`) need manual `sqlx::Type` + `sqlx::Decode` impls. See `library.rs` for the pattern.
- **No auto-scan on startup** — fresh instance has empty DB until populated externally (bench binary or future trigger-scan endpoint).
- **i32 → i64 widening:** External APIs return i32 for year/runtime/vote_count. All domain types use i64 for SQLite INTEGER consistency. Widening casts live in each provider implementation.
- **`ScanError` and `ConfigError` derive Clone + PartialEq + Eq** (review 2026-07-30), matching `ModelError`/`ProviderError` convention.
