# Codebase Context

Last updated: 2026-07-30 (architecture review — type consistency, error derives, docs)

## Current state
Cargo workspace with four member crates bootstrapped:

```
crates/core/      — package `mariner-core`, config system (MAR-002), domain models
                    (MAR-003), metadata provider trait + stub (MAR-006)
crates/api/       — Axum HTTP layer: router, health endpoint, OpenAPI spec,
                    centralized error handling, CORS + tracing middleware
crates/mariner/   — binary crate, opens SQLite DB and applies migrations on startup
crates/mariner-bench/— bench harness, scan throughput verified at 127k files/sec
                       (6 193 files in 48ms), idle RAM not yet measured per ADR-009
```

## Recent improvements (post-commit review)

### Schema changes (`migrations/20260725000001_initial_schema.sql`)
- **`UNIQUE(name)` on `libraries`**: Library names are now unique — they serve as
  the human-facing identifier and `find_by_name` is guaranteed single-row.
- **`updated_at` on `metadata_overrides`**: The table now tracks when an override
  was last modified, matching the convention of all other tables.

### Model code changes
- **`RETURNING *` on all inserts**: Every `insert` function now uses SQLite's
  `RETURNING` clause instead of doing an INSERT + SELECT round-trip. This is
  both faster and safer (no reliance on secondary uniqueness).
- **No production `unwrap()` calls**: `SystemTime::now().duration_since(UNIX_EPOCH)`
  now uses `map_err` → `ModelError::DatabaseError` in all update functions
  (previously violated ADR-006).
- **`media_metadata::update` now takes `&UpdateMediaMetadata` struct**: Replaced
  the 7-positional-parameter signature, removing the `#[allow(clippy::too_many_arguments)]`.
  `UpdateMediaMetadata` is re-exported from `models/mod.rs`.
- **Shared test helper `test_support::now_secs()`**: Eliminates the duplicate
  `fn now()` in every model test module.

### Schema changes (`migrations/20260726000001_add_missing_since.sql`)
- **`missing_since` on `media_items`**: Additive column for soft-delete tracking (MAR-005).
  `NULL` = file present, timestamp = file missing since that scan. Per ADR-011, no
  hard-deletes.

### Model code changes
- **`MediaItem.missing_since: Option<i64>`**: New field on the struct, included in all
  SELECT/RETURNING queries. Existing code that doesn't reference `missing_since` is
  unaffected (it's `Option<i64>`, defaults to `None`).
- **`ScanPreload` struct**: Thin preload type for the scanner's bulk load step — carries
  `id`, `path`, `size`, `mtime`, `missing_since` without the full row.
- **`update_size_mtime`**: New repository function that updates only size/mtime/updated_at
  — deliberately does NOT touch `missing_since` or any metadata-related column.
- **`mark_missing` / `clear_missing`**: Repository functions to set/clear `missing_since`.

### Scanner changes (MAR-005 on top of MAR-004)
- `preload_scan_data` now returns `HashMap<String, ScanPreload>` instead of `HashSet<String>`.
- `handle_file` compares current size/mtime against preloaded values. Unchanged = skip.
  Changed = `update_size_mtime`. Reappeared (was missing) = `clear_missing` first.
- Post-walk: any preloaded path NOT seen during the walk gets `missing_since` set.
- `ScanReport` extended: `files_updated`, `files_marked_missing`, `files_reappeared`.

### New tests
- `unchanged_file_produces_no_update` — verifies `updated_at` unchanged
- `changed_file_updates_size_mtime_without_touching_metadata` — proves metadata row intact
- `removed_file_gets_missing_since_without_deleting_or_touching_metadata` — soft-delete
- `reappeared_file_clears_missing_since` — NULL-back-to-present flow

### Metadata provider trait (`crates/core/src/metadata/`) — MAR-006, MAR-007 & MAR-008
- **`MetadataProvider` trait** (`provider.rs`): Pluggable async trait with two methods —
  `search(query, media_type)` returning `Vec<ProviderSearchResult>`, and
  `fetch_details(provider_id)` returning `ProviderMetadata`. Uses `#[async_trait]`
  (the `async-trait` crate) for dyn compatibility (`Box<dyn MetadataProvider>`).
- **`ProviderError`** (`thiserror` enum): `NotFound`, `AmbiguousMatch`, `InvalidCredentials`,
  `ProviderFailure`, `RateLimited` (added in MAR-009 for MusicBrainz's strict rate limit).
- **`ProviderSearchResult`**: `provider_id`, `title`, `year: Option<i32>`, `media_type: ProviderMediaType`.
- **`ProviderMetadata`**: `provider_id`, `title`, `year`, `media_type`, `runtime`, `overview`,
  `poster_url`, `provider`, `release_date`, `vote_average`, `vote_count`. Carries its own
  `media_type` — results use per-record type, not caller hint.
- **`ProviderMediaType`**: Enum with `Movie`, `Tv`, `Music`, `Other(String)` variants;
  implements `Display` and `FromStr`.
- **`StubProvider`** (`stub.rs`): In-memory canned data — known queries "Inception" (1 movie)
  and "The Matrix" (1 movie + 1 TV). Each stub record includes `release_date`,
  `vote_average`, `vote_count`. Unknown queries/IDs return `ProviderError::NotFound`.
  Implements `Default`.
- **No network calls** — stub only.
- **Dependency**: `async-trait = "0.1"` added to core `[dependencies]`.

#### Tests (7 new — all pass)

### TMDb provider (`crates/core/src/metadata/tmdb.rs`) — MAR-007

**Implemented**: `TmdbProvider` — first real `MetadataProvider` implementation.

#### Authentication
TMDb's **API Read Access Token** sent as a `Bearer` token in the `Authorization`
header. This is TMDb's recommended default auth method and works across both
v3 and v4 endpoints. Source: TMDb authentication docs.

#### Key decisions
- **Provider ID format**: `tmdb-movie-{id}` for movies, `tmdb-tv-{id}` for TV
  series. The prefix encodes the media type so `fetch_details` knows which
  endpoint to call (movie details vs. TV series details).
- **Shared HTTP client**: Providers use `build_http_client()` from
  `http_client.rs` (a `reqwest::Client` with 30s timeout, rustls TLS,
  and a `Mariner/0.1.0` user-agent).
- **Poster URLs**: Constructed as `https://image.tmdb.org/t/p/original{path}`.
- **Error mapping**:
  - 401 → `ProviderError::InvalidCredentials("authentication failed")`
  - 404 → `ProviderError::NotFound`
  - 429 → `ProviderError::ProviderFailure("rate limit exceeded")`
  - Malformed JSON → `ProviderError::ProviderFailure("failed to parse")`

#### Dependencies added
- `reqwest` (core dep) with `json` and `rustls-tls` features
- `wiremock` (dev-dep) for mock HTTP server in tests
- `serde_json` (dev-dep) for test fixtures

#### Config field
- `tmdb_access_token: Option<String>` on `Config` — set via TOML or
  `MARINER_TMDB__ACCESS_TOKEN` env var.

#### Tests (18 new — all pass via wiremock, no real network calls)

| Test | What it covers |
|---|---|
| `tmdb_search_movie_returns_expected_results` | Movie search returns mapped `ProviderSearchResult` |
| `tmdb_search_tv_returns_expected_results` | TV search returns mapped result with correct prefix |
| `tmdb_search_empty_results_for_unknown_query` | Empty results array (200) returns empty vec, not error |
| `tmdb_search_returns_not_found_for_404` | 404 maps to `ProviderError::NotFound` |
| `tmdb_search_returns_invalid_credential_for_401` | 401 maps to `ProviderError::ProviderFailure` |
| `tmdb_search_returns_rate_limited_for_429` | 429 maps to `ProviderError::ProviderFailure` |
| `tmdb_search_malformed_response_does_not_panic` | Garbage response returns parse error, not panic |
| `tmdb_fetch_details_movie_returns_full_metadata` | Movie details: all fields (title, year, runtime, poster, votes) |
| `tmdb_fetch_details_tv_returns_full_metadata` | TV details: first episode runtime as runtime |
| `tmdb_fetch_details_returns_not_found_for_unknown_id` | Unknown TMDb ID returns NotFound |
| `tmdb_fetch_details_returns_not_found_for_malformed_provider_id` | Bad prefix returns NotFound without HTTP call |
| `tmdb_search_through_trait_object_works` | Search through `Box<dyn MetadataProvider>` |
| `tmdb_fetch_details_through_trait_object_works` | Fetch-details through `Box<dyn MetadataProvider>` |

### TVDb provider (`crates/core/src/metadata/tvdb.rs`) — MAR-008

**Implemented**: `TvdbProvider` — second real `MetadataProvider` implementation.

#### Authentication
TVDb v4 requires an explicit login step:
1. POST `/login` with `{"apikey": "..."}`
2. Returns `{"data": {"token": "<jwt>"}, "status": "success"}`
3. The bearer token is valid for **1 month**
4. Subsequent requests use `Authorization: Bearer <token>`

Source: <https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml>

#### Key decisions
- **Lazy login**: No network call at construction. The first `search`/`fetch_details`
  call triggers `POST /login` automatically. This keeps the constructor synchronous
  like `TmdbProvider::new`, despite TVDb's fundamentally different auth model.
- **Auto token refresh**: If any endpoint returns 401 (expired/invalid token), the
  provider transparently re-logins and retries the request exactly once. The caller
  never sees the 401 — unless the re-login also fails, which produces
  `ProviderError::InvalidCredentials`.
- **Provider ID format**: `tvdb-movie-{id}` for movies, `tvdb-tv-{id}` for series.
- **No poster URL construction**: TVDb's response includes full image URLs directly
  (unlike TMDb which returns relative paths). These are passed through as-is.
- **New `ProviderError` variant**: `InvalidCredentials(String)` added to the shared
  error enum so callers can distinguish "needs re-auth" from other failures.
- **Token stored in `Mutex<String>`**: Interior mutability allows token refresh
  through `&self` methods required by the `MetadataProvider` trait.

#### Endpoints used
| Operation | Endpoint |
|---|---|
| Login | `POST /login` |
| Search | `GET /search?query={q}&type={movie|series}` |
| Movie details | `GET /movies/{id}` |
| Series details | `GET /series/{id}` |

#### Error mapping
- 401 (on data endpoint) → auto-refresh + retry; if refresh also fails → `InvalidCredentials`
- 404 → `ProviderError::NotFound`
- 429 → `ProviderError::ProviderFailure("rate limit exceeded")`
- Malformed JSON → `ProviderError::ProviderFailure("failed to parse")`

#### Config field
- `tvdb_api_key: Option<String>` on `Config` — set via TOML or
  `MARINER_TVDB__API_KEY` env var.

#### Tests (17 new — all pass via wiremock, no real network calls)

| Test | What it covers |
|---|---|
| `tvdb_login_successful_token_exchange` | Lazy login succeeds, then search uses exchanged token |
| `tvdb_login_failure_returns_invalid_credentials` | Bad API key returns `InvalidCredentials` |
| `tvdb_search_movie_returns_expected_results` | Movie search returns mapped `ProviderSearchResult` |
| `tvdb_search_tv_returns_expected_results` | TV search returns mapped result with correct prefix |
| `tvdb_search_empty_results_for_unknown_query` | Empty results array (200) returns `NotFound` |
| `tvdb_search_returns_not_found_for_404` | 404 maps to `ProviderError::NotFound` |
| `tvdb_search_returns_invalid_credential_for_401` | 401 triggers auto-refresh + retry, search succeeds |
| `tvdb_search_returns_rate_limited_for_429` | 429 maps to `ProviderError::ProviderFailure` |
| `tvdb_search_malformed_response_does_not_panic` | Garbage response returns parse error, not panic |
| `tvdb_fetch_details_movie_returns_full_metadata` | Movie details: title, year, runtime, poster, score |
| `tvdb_fetch_details_tv_returns_full_metadata` | Series details: title, year, runtime, firstAired, score |
| `tvdb_fetch_details_returns_not_found_for_unknown_id` | Unknown TVDb ID returns NotFound |
| `tvdb_fetch_details_returns_not_found_for_malformed_provider_id` | Bad prefix returns NotFound without HTTP call |
| `tvdb_auto_token_refresh_on_expired_token` | Expired token causes login retry, then search succeeds |
| `tvdb_search_through_trait_object_works` | Search through `Box<dyn MetadataProvider>` |
| `tvdb_fetch_details_through_trait_object_works` | Fetch-details through `Box<dyn MetadataProvider>` |

### MusicBrainz provider (`crates/core/src/metadata/musicbrainz.rs`) — MAR-009

**Implemented**: `MusicBrainzProvider` — third real `MetadataProvider` implementation,
for music metadata via the MusicBrainz API v2.

#### Authentication
MusicBrainz requires **no API key** — it is an open-access API. However, it strictly
requires:
1. A descriptive `User-Agent` header on every request so the team can contact the
   maintainer if misbehaviour is detected.
2. A **1 request per second** rate limit per source IP address, enforced server-side
   via HTTP 503 responses.

Source (rate limiting): <https://musicbrainz.org/doc/MusicBrainz_API/Rate_Limiting>
Source (API overview):  <https://musicbrainz.org/doc/MusicBrainz_API>

#### Key decisions
- **No API key needed** — unlike TMDb/TVDb, MusicBrainz is fully open-access.
- **User-Agent**: `Mariner/0.1.0 ( https://github.com/nouralhadi/mariner )` — follows
  the required format `Application name/<version> ( contact-url )`. This is set
  per-request (overriding the generic `Mariner/0.1.0` from `build_http_client`).
- **Rate limiting**: Simple sequential delay via a `Mutex<Option<Instant>>`. Each
  request checks the elapsed time since the last one and sleeps if less than 1 second
  has passed. Concurrent calls are serialised by the `Mutex`.
- **Provider ID format**: `mb-music-{mbid}` where `{mbid}` is a MusicBrainz UUID.
- **Search targets**: Release-groups (albums) — the closest analogue to a "movie"
  or "TV show" in the music domain.
- **Title format**: `"Album Title — Artist Name"` — the artist name from
  `artist-credit` is appended to the title for disambiguation, since album names
  are often reused by different artists.
- **Year parsing**: `first-release-date` may be a full ISO date (`"1991-09-24"`) or
  just a year (`"2006"`) — the parser handles both by taking the first `-`-delimited segment.
- **No poster/overview**: MusicBrainz doesn't provide synopses or poster URLs in its
  core API response (Cover Art Archive is a separate service — out of scope).
- **New `ProviderError` variant**: `RateLimited(String)` added so callers can
  distinguish "try again later" from other failures, matching MusicBrainz's strict
  rate-limit enforcement (HTTP 503).

#### Endpoints used
| Operation | Endpoint |
|---|---|
| Search release-groups (albums) | `GET /ws/2/release-group?query={query}&fmt=json` |
| Release-group details | `GET /ws/2/release-group/{mbid}?fmt=json&inc=artist-credits+ratings` |

#### Data model mapping
| MusicBrainz field | `ProviderSearchResult`/`ProviderMetadata` |
|---|---|
| `release-group.title` + `artist-credit[0].name` | `title` (formatted as `"Title — Artist"`) |
| `first-release-date` (year portion) | `year: Option<i32>` |
| `rating.value` | `vote_average: Option<f64>` |
| `rating.votes-count` | `vote_count: Option<i32>` |
| `first-release-date` (full) | `release_date: Option<String>` |
| — | `runtime: None` (not applicable for albums) |
| — | `overview: None` (not available via MusicBrainz) |
| — | `poster_url: None` (Cover Art Archive is separate) |

#### Error mapping
- 503 → `ProviderError::RateLimited("MusicBrainz rate limit exceeded")`
- 404 → `ProviderError::NotFound`
- Unsupported media type (only Music) → `ProviderError::ProviderFailure`
- Malformed JSON → `ProviderError::ProviderFailure("failed to parse")`

#### Config field
None — MusicBrainz requires no API key and no configuration.

#### Dependencies added
- `tokio` (core dep) with `time` feature — for rate-limiting sleep
  (`tokio::time::sleep`). Only the `time` feature is enabled; no `rt` or `macros`
  features added to the core dependency.

#### Tests (13 new — all pass via wiremock, no real network calls)

| Test | What it covers |
|---|---|
| `mb_search_returns_expected_results` | Music search returns mapped `ProviderSearchResult` with formatted titles |
| `mb_search_empty_results_for_unknown_query` | Empty results array returns `NotFound` |
| `mb_search_rejects_non_music_library_type` | Movie/TV types return `ProviderFailure` |
| `mb_search_returns_rate_limited_for_503` | 503 maps to distinct `ProviderError::RateLimited` |
| `mb_search_returns_not_found_for_404` | 404 maps to `ProviderError::NotFound` |
| `mb_search_malformed_response_does_not_panic` | Garbage response returns parse error, not panic |
| `mb_fetch_details_returns_full_metadata` | Release-group details: title, year, release_date, rating |
| `mb_fetch_details_without_rating_returns_none` | Detail with no rating returns None for vote fields |
| `mb_fetch_details_returns_not_found_for_unknown_id` | Unknown MBID returns NotFound |
| `mb_fetch_details_returns_not_found_for_malformed_provider_id` | Bad prefix returns NotFound without HTTP call |
| `mb_user_agent_header_is_sent_on_every_request` | Verifies the exact User-Agent header is sent (wiremock header matcher) |
| `mb_search_through_trait_object_works` | Search through `Box<dyn MetadataProvider>` |
| `mb_fetch_details_through_trait_object_works` | Fetch-details through `Box<dyn MetadataProvider>` |

#### Shared HTTP client (`crates/core/src/metadata/http_client.rs`)

`build_http_client()` returns a `HttpClient` (`reqwest::Client`) with:
- 30-second per-request timeout
- User-Agent: `Mariner/0.1.0`
- TLS backend: rustls (no native OpenSSL dependency)
- HTTP/2 enabled (reqwest default)

All providers reuse this factory instead of configuring their own
`reqwest::Client`.

MusicBrainz overrides the User-Agent per-request (via `.header("User-Agent", ...)`)
because its policy requires a contact URL, not just an application name.

| Test | What it covers |
|---|---|
| `stub_search_returns_canned_results_for_known_query` | Search "Inception" returns expected canned data |
| `stub_search_returns_results_with_own_media_types_not_caller_hint` | Matrix search returns Movie+TV, each correctly labeled (not echoed from caller hint) |
| `stub_search_returns_error_for_unknown_query` | Unknown query returns `NotFound`, not empty-success |
| `stub_fetch_details_returns_canned_metadata_for_known_id` | Known ID returns full metadata |
| `stub_fetch_details_returns_error_for_unknown_id` | Unknown ID returns `NotFound` |
| `metadata_provider_trait_object_search_works` | Search through `Box<dyn MetadataProvider>` |
| `metadata_provider_trait_object_fetch_details_works` | Fetch-details through `Box<dyn MetadataProvider>` |

### NFO file import/export (`crates/core/src/metadata/nfo.rs`) — MAR-010

A standalone module (not a `MetadataProvider` impl — the trait's search/fetch shape
doesn't fit reading a file that is already on disk).

**Public API:**

- `import(nfo_path: &Path) -> Result<ProviderMetadata, NfoError>` — parses a
  movie NFO XML file into the shared `ProviderMetadata` struct.
- `export(nfo_path: &Path, metadata: &ProviderMetadata) -> Result<(), NfoError>`
  — writes a valid movie NFO XML file from provider metadata.
- `nfo_path_for(media_path: &Path) -> PathBuf` — derives the deterministic NFO
  path from a media item's path (same directory, same stem, `.nfo` extension).

**Supported schema:** Movie NFO only (`<movie>` root element with `<title>`,
`<year>`, `<plot>`, `<runtime>`, `<premiered>`, `<rating>`, `<votes>`, `<poster>`).
TV-episode NFO (`<episodedetails>`) support deferred — explicitly not handled.

**Error variants** (`NfoError` via `thiserror`):

| Variant | Meaning |
|---|---|
| `MalformedXml(String)` | Invalid XML or unexpected element structure |
| `MissingField(String)` | Required element absent (e.g. `<title>`) |
| `IoError(String)` | File read/write failure |
| `UnsupportedType(String)` | Root element is not `<movie>` |

**Design decisions:** Export is deliberately standalone — it is **not** wired
into the scanner or any automatic trigger (per ADR-011 — writing into a user's
media library is a human-in-the-loop action). Export path must always be
derived from the media item's own path via `nfo_path_for`, never from metadata
content.

**Dependency added:** `quick-xml = "0.41"` with the `serialize` feature.

**Tests (11 named tests, real XML fixture strings, no network calls):**

| Test | What it verifies |
|---|---|
| `import_parses_well_formed_nfo_into_provider_metadata` | Full NFO maps to correct ProviderMetadata |
| `import_handles_minimal_nfo_with_only_title` | Minimal NFO (title only) still works |
| `import_malformed_xml_returns_malformed_xml_error` | Malformed XML → `MalformedXml` error |
| `import_missing_title_returns_missing_field_error` | No `<title>` → `MissingField` error |
| `import_empty_title_returns_missing_field_error` | Empty `<title>` → `MissingField` error |
| `import_nonexistent_file_returns_io_error` | Missing file → `IoError` |
| `export_round_trips_to_equivalent_data` | export → import yields same data |
| `export_writes_valid_xml` | Output has XML declaration + `<movie>` root |
| `export_path_derived_from_media_path_not_metadata` | Export uses caller-supplied path, not metadata title |
| `nfo_path_for_replaces_extension` | `.mkv` → `.nfo` |
| `nfo_path_for_preserves_directory` | Directory path preserved |
| `nfo_path_for_handles_no_parent` | Bare filename works |

Root files: `Cargo.toml` (workspace), `.gitignore`, `rust-toolchain.toml`,
`LICENSE-MIT`, `LICENSE-APACHE`, `README.md`.

Migrations directory: `migrations/` at workspace root (sqlx convention).

### Local metadata cache layer (`crates/core/src/models/media_metadata.rs`) — MAR-011

MAR-011 adds the glue between provider fetches and the database: given a
`media_item_id` and a `ProviderMetadata`, persist it so repeat lookups don't
re-hit the network.

**New repository functions:**

- `upsert_from_provider(pool, media_item_id, &ProviderMetadata) -> Result<MediaMetadata, ModelError>`
  — inserts a new `media_metadata` row if none exists, or replaces the existing
  provider-sourced row. Uses `ON CONFLICT(media_item_id) DO UPDATE` with the
  `excluded` pseudo-table, so `id` and `created_at` remain stable across updates.
  Never touches `metadata_overrides` — manual overrides survive re-fetches.
- `find_optional_by_media_item_id(pool, media_item_id) -> Result<Option<MediaMetadata>, ModelError>`
  — cache-check function: returns `None` instead of an error when no metadata
  exists, so callers can decide whether to hit a provider without pattern-matching
  on `ModelError`.

**Key design decisions:**

- **The database *is* the cache.** No separate in-memory or external cache layer
  (no LRU, no Redis) for v1 — `media_metadata` already serves this purpose; a
  caller checks for an existing row via `find_optional_by_media_item_id` before
  deciding whether to hit a provider at all.
- **Upserting provider-sourced metadata must never touch `metadata_overrides`.**
  Test `upsert_does_not_touch_existing_overrides` proves this: insert override →
  re-fetch → override still intact.
- **No automatic staleness/refresh logic.** Explicit re-fetch only — time-based
  cache invalidation is deferred to a future task.

**Tests (5 new — all pass):**

| Test | What it verifies |
|---|---|
| `upsert_creates_new_row` | Upsert on a fresh item creates a row with all fields mapped correctly from `ProviderMetadata` |
| `upsert_replaces_existing_provider_row` | Second upsert replaces all provider-sourced values, keeps `id` and `created_at` stable, bumps `updated_at` |
| `upsert_does_not_touch_existing_overrides` | Override survives after provider re-fetch — the critical MAR-011 guarantee |
| `find_optional_by_media_item_id_returns_none_when_absent` | Returns `None` (not an error) for nonexistent item |
| `find_optional_by_media_item_id_returns_some_when_present` | Returns `Some` for an item with existing metadata |

### Manual metadata override/editing (`crates/core/src/models/metadata_override.rs`) — MAR-012

MAR-012 builds the logic layer on top of MAR-003's `metadata_overrides` schema and
MAR-011's provider-sourced cache: apply a manual edit to one field, read the *effective*
metadata (provider values with overrides layered on top), and revert a single field.

**New type:**

- `EffectiveMetadata` — contains the 5 overridable fields with overrides applied
  (`title: String`, `year: Option<i64>`, `runtime: Option<i64>`,
  `overview: Option<String>`, `poster_url: Option<String>`) plus all non-overridable
  provider fields (`provider_id`, `provider`, `release_date`, `vote_average`,
  `vote_count`) and a `has_overrides: bool` flag. Re-exported from `models/mod.rs`.

**New repository functions:**

- `apply_override(pool, media_item_id, field_name, value)` — inserts a new override
  or updates an existing one for the given field. Validates `field_name` against the
  known set **and** `override_value` shape (`year`/`runtime` must parse as `i64`, all
  values must be non-empty) before writing. Reuses existing `insert`/`update`
  internally.
- `clear_override(pool, media_item_id, field_name)` — deletes the override for the
  given field, reverting to the provider value. Idempotent. Validates `field_name`.
- `effective_metadata(pool, media_item_id)` — reads `MediaMetadata` from the provider
  cache, loads all active overrides, and layers them field by field. Returns `None`
  when no `media_metadata` row exists. Since `apply_override` already validates value
  shape, the `i64` parses in this function are guaranteed to succeed; a failure
  here would indicate data corruption.

**Supported override fields (`OVERRIDE_FIELDS` constant):**
`title`, `year`, `overview`, `runtime`, `poster_url`.

**New error variants** (`models/error.rs`):

- `InvalidFieldName(String)` — returned when an unrecognised field name is passed to
  `apply_override` or `clear_override`. The error message lists valid fields.
- `InvalidFieldValue { field_name, message }` — returned when a value fails
  type-specific validation (e.g. non-numeric string for `year` or `runtime`, empty
  string for any field). Added post-review to prevent the "accepted, then silently
  ignored" bug where numeric fields stored unparseable strings.

**Value validation** (internal `validate_override_value`):

- `year` / `runtime`: must parse as `i64`
- All fields: must be non-empty
- Enforced at `apply_override` time, before any DB write

**Tests (16 new, replacing the original 12 — all pass):**

| Test | What it verifies |
|---|---|
| `apply_override_inserts_new_override` | First call creates a new override row |
| `apply_override_updates_existing_override` | Second call updates value and bumps `updated_at` |
| `apply_override_rejects_invalid_field_name` | Unknown field name returns `InvalidFieldName` |
| `clear_override_removes_override_and_reverts_to_provider_value` | Deletes override; `find_by_media_item_id_and_field` returns `MetadataOverrideNotFound` |
| `clear_override_is_idempotent` | Clearing nonexistent override succeeds |
| `clear_override_rejects_invalid_field_name` | Unknown field name returns `InvalidFieldName` |
| `apply_override_changes_effective_value` | Override title+year; effective metadata reflects both |
| `effective_metadata_with_no_overrides_equals_provider_data` | All overridable + non-overridable fields match provider values; `has_overrides = false` |
| `clear_override_reverts_to_provider_value` | Override then clear; effective title reverts to provider value |
| `effective_metadata_returns_none_when_no_metadata_row` | No `media_metadata` row → `None` |
| `effective_metadata_layers_only_specified_fields` | Only overridden fields change; untouched fields pass through |
| `invalid_field_name_is_rejected` | `apply_override` with bogus field via API returns `InvalidFieldName` |
| `all_override_fields_are_accepted_and_survive_roundtrip` | Every field with type-appropriate value survives write→effective−metadata round-trip |
| `apply_override_rejects_non_numeric_year` | `"not-a-number"` for year → `InvalidFieldValue` |
| `apply_override_rejects_non_numeric_runtime` | `"abc"` for runtime → `InvalidFieldValue` |
| `apply_override_rejects_empty_value` | Empty string for any field → `InvalidFieldValue` |
| `apply_override_accepts_valid_numeric_values` | `"1999"`, `"0"`, `"-1"` all accepted for numeric fields |

## API scaffolding (`crates/api/`) — MAR-013

### Router structure

<!-- Keep this table in sync with the route definitions in crates/api/src/routes/ -->

| Prefix | Route | Method | Handler | OpenAPI tag |
|---|---|---|---|---|
| `/api/v1` | `/health` | GET | `routes::health::health_check` | `system` |
| `/api/v1` | `/openapi.json` | GET | `routes::openapi::serve_spec` (compile-time constant from `ApiDoc::openapi()` — no script) | — |
| `/api/v1` | `/docs` | GET | utoipa-scalar (Scalar UI HTML, spec embedded) | — |
| `/api/v1` | `/libraries` | GET | `routes::libraries::list_libraries` | `libraries` |
| `/api/v1` | `/libraries/{id}` | GET | `routes::libraries::get_library` | `libraries` |
| `/api/v1` | `/libraries/{id}/items` | GET | `routes::libraries::get_library_items` | `libraries` |
| `/api/v1` | `/items/{id}` | GET | `routes::items::get_item` | `items` |

### Middleware stack (innermost first)

1. **Versioned API routes** nested under `/api/v1`
2. **Scalar UI** + OpenAPI JSON spec
3. **Request tracing/logging** via `tower-http::TraceLayer`
4. **CORS** via `tower-http::CorsLayer` (permissive — tightened later)

### Shared state

`AppState { db: SqlitePool }` — the only shared state at this point.
Injectable into handlers via Axum's `State` extractor.

### Error-to-HTTP mapping

Every API handler returns errors through [`ApiError`] which wraps the
internal error types and maps them to a consistent JSON body:

```json
{
    "code": "not_found",
    "message": "library not found: movies"
}
```

| Internal error | HTTP status | Error code |
|---|---|---|
| `ModelError::LibraryNotFound` | 404 | `not_found` |
| `ModelError::MediaItemNotFound` | 404 | `not_found` |
| `ModelError::MediaMetadataNotFound` | 404 | `not_found` |
| `ModelError::MetadataOverrideNotFound` | 404 | `not_found` |
| `ModelError::UserNotFound` | 404 | `not_found` |
| `ModelError::InvalidLibraryType` | 422 | `unprocessable_entity` |
| `ModelError::InvalidFieldName` | 422 | `unprocessable_entity` |
| `ModelError::InvalidFieldValue` | 422 | `unprocessable_entity` |
| `ModelError::DatabaseError` | 500 | `internal_server_error` |
| `ProviderError::NotFound` | 404 | `not_found` |
| `ProviderError::AmbiguousMatch` | 409 | `conflict` |
| `ProviderError::InvalidCredentials` | 401 | `unauthorized` |
| `ProviderError::ProviderFailure` | 502 | `bad_gateway` |
| `ProviderError::RateLimited` | 429 | `too_many_requests` |
| `ScanError::InvalidLibraryPath` | 422 | `unprocessable_entity` |
| `ScanError::DatabaseError` | 500 | `internal_server_error` |
| `ScanError::FsError` | 500 | `internal_server_error` |
| `ConfigError::FileNotFound` | 404 | `not_found` |
| `ConfigError::ParseError` | 422 | `unprocessable_entity` |
| `ConfigError::InvalidEnvVar` | 422 | `unprocessable_entity` |
| `ApiError::Internal` | 500 | `internal_server_error` |

### Tests (44 new — all pass)

#### Error mapping tests (18)
- Every error variant in `ModelError`, `ProviderError`, `ScanError`, `ConfigError`
  plus `ApiError::Internal` has a dedicated test asserting the correct HTTP
  status code and error body shape.

#### Health endpoint tests (2)
- `health_check_returns_200` — status 200
- `health_check_body_has_ok_status` — body contains `{"status": "ok"}`

#### Router integration tests (3)
- `health_route_returns_200` — full stack via `create_router`
- `openapi_json_is_reachable` — OpenAPI 3.1.0 spec served at `/api/v1/openapi.json`
- `scalar_ui_is_reachable` — Scalar UI HTML served at `/api/v1/docs`

#### spawn_blocking concurrency test (1)
- `blocking_handler_does_not_stall_concurrent_requests` — fires two 200ms
  blocking requests and one instant request concurrently via `tokio::join!`,
  asserting total elapsed < 500ms. Proves that `spawn_blocking` is used
  correctly and blocking work does not stall the async runtime.

#### Library browsing endpoints — MAR-014 (20 new)
- **`routes::libraries::tests` (14):** `list_libraries_returns_all_libraries`,
  `list_libraries_returns_empty_array_when_none`, `get_library_returns_library_by_id`,
  `get_library_returns_404_for_nonexistent_id`, `library_items_returns_paginated_items_with_metadata`,
  `library_items_paginates_past_boundary`, `library_items_offset_exceeds_total_returns_empty_items`,
  `library_items_returns_404_for_nonexistent_library`,
  `library_items_default_pagination_is_sane`, `item_response_includes_effective_metadata`,
  `item_response_without_metadata_has_null_title`, `clamp_pagination_enforces_upper_bound`,
  `clamp_pagination_enforces_lower_bound`, `clamp_pagination_uses_defaults`
- **`routes::items::tests` (3):** `get_item_returns_item_with_metadata`,
  `get_item_returns_404_for_nonexistent_id`, `get_item_returns_null_metadata_when_no_metadata_row`

### DTO shapes (MAR-014)

Response DTOs are defined in a shared `routes::dto` module so both `libraries.rs`
and `items.rs` use them without cross-module imports:

- **`LibraryResponse`**: `{ id, name, type, item_count, created_at, updated_at }`
- **`ItemResponse`**: `{ id, library_id, path, size, mtime, missing_since, created_at,
  updated_at }` + effective metadata fields (`title`, `year`, `runtime`, `overview`,
  `poster_url`, `provider_id`, `provider`, `release_date`, `vote_average`, `vote_count`,
  `has_overrides`). `title` is `null` when no metadata row exists.
- **`PaginatedItemsResponse`**: `{ items: Vec<ItemResponse>, total, offset, limit }`

### Pagination defaults

- Default `limit`: 20
- Maximum `limit`: 100 (enforced — exceeding this silently clamped)
- Minimum `limit`: 1 (enforced — 0 or negative silently clamped)
- Default `offset`: 0
- Query params: `offset` (optional i64), `limit` (optional i64)

### Shared state update (MAR-014)

`AppState` now implements `FromRef<AppState> for SqlitePool` so handlers can extract
`SqlitePool` directly via `State(db): State<SqlitePool>` without reaching into
`AppState.db`.

### API dev-dependencies added (MAR-014)

- `mariner-core = { path = "../core", features = ["test-utils"] }` — pulls in `sqlx/migrate` + `sqlx/macros` transitively for in-memory test pool setup (ADR-018)

### Dependencies added to `crates/api`

- `tower = "0.5"` — for `ServiceExt::oneshot` in tests
- `tower-http = { version = "0.6", features = ["cors", "trace"] }` — middleware
- `tracing = "0.1"` — telemetry
- `serde = { version = "1", features = ["derive"] }` — serialization
- `serde_json = "1"` — JSON support
- `utoipa = { version = "5", features = ["axum_extras"] }` — OpenAPI
- `utoipa-scalar = { version = "0.2", features = ["axum"] }` — Scalar UI
- `thiserror = "2"` — error derives
- `sqlx = { workspace = true }` — for `SqlitePool` in `AppState`
- `anyhow = "1"` — permitted at API boundary per ADR-006

### Dependencies added to `crates/mariner`

- `tracing = "0.1"`
- `tracing-subscriber = { version = "0.3", features = ["env-filter"] }`
- Tokio `net` and `time` features (for `TcpListener`)

## Configuration system (`crates/core/src/config.rs`)

Three-layer precedence (later overrides earlier):
1. **Built-in defaults** — hardcoded `Default` impls
2. **TOML config file** — optional `mariner.toml` in CWD, or explicit path
3. **Environment variables** — prefixed `MARINER_`, double-underscore (`__`)
   separates nested keys (e.g. `MARINER_SERVER__PORT`)

### Config struct covers:
- **Server** — bind address (default `127.0.0.1`) and port (default `7797`)
- **Libraries** — `Vec<PathBuf>`, empty by default; semicolon-separated via env var
- **Database** — path (default `./data/mariner.db`)
- **Log level** — enum `LogLevel` (default `Info`)
- **TMDb access token** — `tmdb_access_token: Option<String>`
- **TVDb API key** — `tvdb_api_key: Option<String>`

### `Config::load(path: Option<&Path>) -> Result<Config, ConfigError>`
- `Some(path)` — file must exist or returns `ConfigError::FileNotFound`
- `None` — tries `mariner.toml` silently; absent file is not an error
- TOML parse errors return `ConfigError::ParseError` with a descriptive message
- Invalid env var values return `ConfigError::InvalidEnvVar` — never panics

### Error type: `ConfigError`
- Uses `#[derive(thiserror::Error)]` with `#[error(...)]` format strings

## Domain models — repository pattern (`crates/core/src/models/`)

Per **ADR-014**, each module owns both the struct *and* every typed async function
that touches that table. Callers (tests, scanner, API handlers) use repository
functions; they never write SQL directly.

### `library.rs`
- `Library` struct — `id`, `name`, `type` (LibraryType), timestamps
- `LibraryType` enum — Movie, Tv, Music, Other; implements `sqlx::Type`+`Decode` for DB round-trips
- `NewLibrary` — insert payload
- Repository functions: `insert`, `find_by_id`, `find_by_name`, `count`, `delete`
- **Test module co-located** — `insert_and_query_library`, `count_returns_zero_on_empty_database`, `delete_library_with_media_items_fails`

### `media_item.rs`
- `MediaItem` struct — `id`, `library_id`, `path`, `size`, `mtime`,
  `missing_since: Option<i64>` (MAR-005), timestamps
- `MediaItemWithLibrary` — flat JOIN result with library name and type
- `NewMediaItem` — insert payload
- `ScanPreload` — thin struct (id, path, size, mtime, missing_since) for scanner
  preload step
- Repository functions: `insert`, `find_by_id`, `find_with_library_by_id`,
  `find_scan_preload_by_library_id`, `update_size_mtime`, `mark_missing`,
  `clear_missing`
- Repository functions added in MAR-014: `find_by_library_id_paginated` (offset/limit),
  `count_by_library_id`, `counts_by_library_ids` (batch-count via `QueryBuilder`)
- **Test module co-located** — `insert_media_item_linked_to_library`, `duplicate_library_id_path_is_rejected`, `nonexistent_library_id_is_rejected`

### `media_metadata.rs`
### `media_metadata.rs` [L424-442]
- `MediaMetadata` struct — one row per media item (provider-sourced values): `title`, `year`, `runtime`, `overview`, `poster_url`, `provider`
- `NewMediaMetadata` — insert payload; `UpdateMediaMetadata` — update payload
- Repository functions: `insert`, `find_by_media_item_id`, `find_optional_by_media_item_id`,
  `update`, `delete`, `upsert_from_provider`
- **Test module co-located** — 13 tests covering insert, find, update, delete, upsert, optional-find

### `metadata_override.rs`
- `MetadataOverride` struct — manual edits layered on provider values: `media_item_id`, `field_name`, `override_value`, `created_at`
- `NewMetadataOverride` — insert payload
- Repository functions: `insert`, `find_by_media_item_id`, `find_by_media_item_id_and_field`, `update`, `delete`
  - `update` returns `MetadataOverrideNotFound` if no row matches the `media_item_id` + `field_name`
  - `delete` is idempotent — always returns `Ok(())`
- **Test module co-located** — covers insert, duplicate-UNIQUE rejection, empty find, field-specific find (happy + nonexistent), update (happy + nonexistent), delete (happy + nonexistent/idempotent)

### `user.rs`
- `User` struct — `username`, `password_hash` (opaque PHC string), `display_name`, `is_admin`, timestamps
- `NewUser` — insert payload
- Repository functions: `insert`, `find_by_username`, `find_by_id`
- **Test module co-located** — `insert_user_round_trips_correctly`

### Error type (`error.rs`)
- `ModelError` — `thiserror` enum with per-entity NotFound variants + InvalidLibraryType + DatabaseError

### Scanner engine (`crates/core/src/scanner.rs`)

MAR-004 + MAR-005: Filesystem scanner with change detection and missing-file
handling. Walks a library's root path recursively, filters by extension per
library type, inserts new files, detects size/mtime changes, marks missing
files (soft-delete via `missing_since`), and detects reappeared files.

### Extension lists (hardcoded, per library type)
- **Movie / Tv**: `mp4`, `mkv`, `avi`, `mov`, `wmv`, `flv`, `webm`, `m4v`
- **Music**: `mp3`, `flac`, `wav`, `aac`, `ogg`, `wma`, `m4a`, `opus`
- **Other**: empty (no automatic matching)

### Entry point
- `scan_library(library: &Library, root_path: &Path, pool: &SqlitePool) -> Result<ScanReport, ScanError>`
  - Validates the root path exists and is a directory
  - Preloads all scan data via `media_item::find_scan_preload_by_library_id()`
    as a `HashMap<String, ScanPreload>` (id, size, mtime, missing_since)
  - Internally split: `walk_directory` (iterative DFS), `handle_entry` (dotfile
    check, symlink-aware dir detection), `handle_file` (extension check,
    metadata read, DB upsert)
  - Follows symlinks to directories (`path.is_dir()` follows symlinks, unlike
    `DirEntry::file_type().is_dir()`)
  - Tracks canonicalised paths to detect symlink loops
  - Per-file issues accumulate into `ScanReport.issues` (`Vec<ScanIssue>`);
    single failures do not abort

### MAR-005 change detection (incremental rescans)
- **Unchanged file**: preloaded size/mtime match current filesystem values →
  increment `files_skipped`, no DB write. Verified by asserting `updated_at`
  does not change.
- **Changed size/mtime**: `update_size_mtime()` updates only the
  `size`, `mtime`, and `updated_at` columns. The `media_metadata` row for that
  item is completely untouched — a re-encoded file's TMDb match and any manual
  overrides survive unchanged.
- **Missing file**: files in the preloaded set that are NOT found during the
  directory walk have `missing_since` set to the current time via
  `mark_missing()`. The row is **not** deleted (ADR-011). The item's
  `media_metadata` row is also not deleted.
- **Reappeared file**: a file that was previously missing (has `missing_since`)
  and is found again on disk has `missing_since` cleared back to `NULL` via
  `clear_missing()`. Its size/mtime are then compared and updated if changed.

### ScanReport / ScanIssue
- `files_found`: total matching files on disk
- `files_inserted`: newly inserted rows
- `files_skipped`: already in DB with unchanged size/mtime
- `files_updated`: size or mtime changed (update in place)
- `files_marked_missing`: previously-known files no longer on disk
- `files_reappeared`: previously-missing files found again
- `issues: Vec<ScanIssue>` — structured per-entry issue: `path` + `message`

### Tests (MAR-004 + MAR-005)
- Extension filtering for movie, music, and other library types
- Hidden files/directories are skipped
- Second scan does not insert duplicates
- **Unchanged file produces no update** (verifies `updated_at` unchanged)
- **Changed file updates size/mtime without touching metadata** (verifies
  `media_metadata` row is intact after update)
- **Removed file gets `missing_since` without deleting or touching metadata**
  (verifies soft-delete + metadata survival)
- **Reappeared file clears `missing_since`** (verifies NULL-back-to-present)
- Unreadable directory is recorded as an error; rest of scan completes
- Two libraries scanning the same directory don't cross-contaminate
- Nonexistent root path and file-as-root-path return `InvalidLibraryPath`
- Symlink loop does not cause infinite loop
- Symlink-to-directory is traversed (NAS-mount pattern)

`tempfile` added as core dev-dependency for temporary directory fixtures.

Integration test (`crates/mariner/src/db.rs`)
- `metadata_override_does_not_destroy_provider_values` — cross-table contract test
  (proves original provider values survive an override)

## Shared test support (`crates/core/src/test_support.rs`)

`#[cfg(test)] pub mod test_support` — provides `test_pool() -> SqlitePool`:
- In-memory SQLite with migrations applied
- Used by every model-file test module to avoid boilerplate duplication
- Requires `sqlx`'s `migrate` + `macros` features in core's `[dev-dependencies]` only
  (never leaks into production builds)

## Database lifecycle (`crates/mariner/src/db.rs`)

- `init_pool(path: &Path) -> Result<SqlitePool, DbError>` — creates parent dirs if needed,
  opens SQLite file, runs pending migrations, returns pool
- `init_test_pool() -> Result<SqlitePool, DbError>` (test-only) — in-memory SQLite for testing
- `DbError` enum: `PoolError`, `MigrationError`
- Tests are **lifecycle-only**: migration application, directory creation, re-init idempotency
  (all verified **through repository functions** per ADR-014, not inline SQL)
- Uses `tempfile` crate (dev-dependency) for filesystem-level lifecycle tests

### Migrations

#### `migrations/20260725000001_initial_schema.sql` (MAR-003)

Tables: `libraries`, `media_items`, `media_metadata`, `metadata_overrides`, `users`

Key design decisions locked in:
- **Foreign keys use `ON DELETE RESTRICT`** — deleting a library with items fails loudly
  (no silent cascade; ADR-011). Applies to all FK relationships in this schema.
- **Metadata overrides are additive, not destructive.** Provider values live in
  `media_metadata`. Manual edits go into `metadata_overrides` (field_name + value).
  The original provider values are always retrievable.
- **Password hashes: Argon2id, PHC format.** Stored in a single `password_hash` column
  as an opaque string. Actual hashing logic is MAR-025.
- **Timestamps: Unix epoch seconds, stored as `INTEGER`.** Applies to all `created_at`
  and `updated_at` columns, plus `media_items.mtime`.
- **Uniqueness constraint: `UNIQUE(library_id, path)` on `media_items`** — guards
  against scanner bugs inserting duplicate rows.

#### `migrations/20260726000001_add_missing_since.sql` (MAR-005)

Additive migration — does not modify any existing columns or constraints.
- Adds `missing_since INTEGER` (nullable) to `media_items`.
- `NULL` means the file is present on disk. A Unix timestamp means the file was
  found missing during a rescan (soft-delete per ADR-011).
- If a previously-missing file reappears, the scanner clears this back to `NULL`.

### sqlx dependency — workspace inheritance

`sqlx` version and base features declared once in `[workspace.dependencies]` at root
`Cargo.toml` (per Cargo workspace dep convention, decided after MAR-003-1):

```toml
[workspace.dependencies]
sqlx = { version = "0.9", default-features = false, features = ["runtime-tokio", "sqlite", "derive"] }
```

| Crate | How it references sqlx | Additional features |
|---|---|---|
| `crates/core` `[dependencies]` | `sqlx.workspace = true` | (inherits base only) |
| `crates/core` `[dev-dependencies]` | `sqlx = { workspace = true, features = ["migrate", "macros"] }` | `migrate`, `macros` (test only) |
| `crates/mariner` `[dependencies]` | `sqlx = { workspace = true, features = ["migrate", "macros"] }` | `migrate`, `macros` |

`migrate` never enters the production build through `mariner-core`. Verified via
`cargo tree -p mariner -e features | grep migrate`.

No TLS features required (SQLite is local-file, not network).

### Other key dev-dependencies
- `tokio` (mariner): `rt`, `macros`, `fs`
- `tokio` (core, dev): `rt`, `macros`
- `tempfile` (mariner, dev): lifecycle test temp directories

## Known environment facts
- Language/toolchain: Rust, stable channel (pinned via `rust-toolchain.toml`)
- Verified: `cargo build --workspace`, `cargo check --workspace`, `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`, `cargo test --workspace` all pass
- Binary `mariner` loads config, opens SQLite DB, applies migrations, prints "Database ready"
- Web framework: Axum (ADR-002)
- Database: SQLite via sqlx — migrations in `migrations/` (ADR-003, MAR-003)
  - Pool created in `crates/mariner/src/db.rs`, called from `main.rs`
- Error handling: `thiserror` in core (ConfigError, ModelError, DbError), `anyhow` at
  the api/mariner boundary (ADR-006)
- Licensing: dual MIT / Apache-2.0 (ADR-007)
- Metadata providers: pluggable trait in core (ADR-005)
- Agent model: DeepSeek (ADR-010)

## Config-field anti-drift checklist (enforced by AGENTS.md + tests)

When adding or changing a config field, three things must happen:
1. **TOML placement** — In `mariner.toml.example`, top-level fields MUST
   appear before the first `[section]` header; section fields MUST go inside
   their section. Fields in the wrong section are silently dropped by serde.
2. **Env-var cleanup** — Add every new `MARINER_*` env var to the
   `MARINER_ENV_VARS` constant in `config.rs` so test cleanup doesn't leak.
3. **Test guard** — The `test_example_toml_structure` test in `config.rs`
   must cover the new field, proving it lands in the right struct field
   through TOML deserialization (not just env-var override).

**History:** This checklist was added post-hoc after the original
`mariner.toml.example` had `libraries`, `log_level`, `tmdb_access_token`,
and `tvdb_api_key` nested inside the wrong `[section]` blocks — serde
silently dropped them. The example file and test module were both fixed
in one batch to ensure they can't drift apart again.

## Known issues / gotchas
- **Crate name collision — do not name a crate `core`**: The `config` module in
  MAR-002 was originally in a crate named `core`. When `rustdoc` compiles
  doctests, it injects the crate into scope under its package name — so a crate
  named `core` shadows the real `::core` standard-library crate. Any macro that
  generates absolute paths like `::core::fmt::...` (e.g. `thiserror::Error`,
  `serde::Deserialize` in some configurations) breaks with spurious
  "cannot find ... in `core`" errors. Fixed by renaming the package to
  `mariner-core`.
  Watch for this in any future crate: avoid package names that collide with
  Rust's prelude or std crates (`std`, `core`, `alloc`, `proc_macro`, `test`).
- **Parallel test env-var pollution**: Tests that set `MARINER_` env vars use
  a global `Mutex` (`ENV_LOCK`) to serialise access, since `std::env::set_var`
  is documented as unsafe in multi-threaded contexts.
- **Migration path**: `sqlx::migrate::Migrator::new()` resolves paths relative
  to `CARGO_MANIFEST_DIR` at compile time. The mariner crate is at `crates/mariner/`,
  so migration paths traverse up two levels to the workspace root then into
  `migrations/`. This is handled in `db.rs` but must be replicated if another
  crate needs to run migrations directly.
- **sqlx::FromRow + custom enums**: Custom enums stored as TEXT (like `LibraryType`)
  need manual `sqlx::Type` and `sqlx::Decode` implementations to bridge the enum
  to/from the DB string. See `library.rs` for the pattern.
#### `migrations/20260726000002_extend_media_metadata.sql` (MAR-006 post-review)

Additive migration — does not modify any existing columns or constraints.
- Adds `provider_id TEXT` — external service's own identifier (e.g. TMDb ID "550").
  This field exists in `ProviderMetadata` but had no DB column before.
- Adds `release_date TEXT` — ISO 8601 date string (more precise than `year`).
- Adds `vote_average REAL` — average rating from the provider.
- Adds `vote_count INTEGER` — number of votes the rating is based on.
- Genres and cast/crew deferred to MAR-011.

### Extended model fields (`models/media_metadata.rs`)

- **No auto-scan on startup**: The binary crate starts the HTTP server but does not
  trigger a library scan. A fresh Mariner instance has no media in the database
  until populated externally (e.g., via `mariner-bench` or a future trigger-scan
  endpoint). This gap will be closed by MAR-018 (direct-play streaming) or a
  dedicated startup-scan task.
- **i32 → i64 widening at provider boundary**: External APIs (TMDb, TVDb, MusicBrainz)
  return i32 for year, runtime, and vote_count. The domain types (`ProviderMetadata`,
  `ProviderSearchResult`, `MediaMetadata`, `EffectiveMetadata`, `ItemResponse`) all use
  i64 for consistency with SQLite INTEGER columns. Widening casts live in each
  provider's `fetch_details`/`search` implementation — they're the single correct
  place for this conversion.
- **`ScanError` and `ConfigError` now derive `Clone` + `PartialEq` + `Eq`**
  (2026-07-30 review), matching the convention established by `ModelError` and
  `ProviderError`.
