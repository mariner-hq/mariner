# Mariner -- Architecture

Last updated: 2026-08-03

---

## 1. System Overview

Mariner is a self-hosted media server written in Rust. It scans local media
folders, enriches files with metadata from external providers (TMDb, TVDb,
MusicBrainz), and exposes everything over a REST API. The entire system
compiles to a single binary that embeds its own SQLite database and
OpenAPI specification.

```mermaid
graph TD
    CONFIG[Config<br/>TOML file + MARINER_* env vars]
    CORE[Core<br/>scanner, domain models]
    PROVIDERS[Metadata Providers<br/>TMDb, TVDb, MusicBrainz]
    DB[(SQLite<br/>migrations embedded)]
    API[API Layer<br/>Router, Error Mapping, DTOs]
    MW[Middleware<br/>CORS, Tracing, Auth, Scalar UI]
    HTTP((HTTP :7797))

    CONFIG --> CORE
    PROVIDERS --> CORE
    CORE --> DB
    DB --> API
    API --> MW
    MW --> HTTP

    style CONFIG fill:#455a64,color:#fff
    style CORE fill:#1565c0,color:#fff
    style PROVIDERS fill:#2e7d32,color:#fff
    style DB fill:#f57f17,color:#fff
    style API fill:#6a1b9a,color:#fff
    style MW fill:#37474f,color:#fff
```

---

## 2. Crate Architecture

```mermaid
graph TD
    subgraph "crates/mariner -- binary crate"
        MAIN[main.rs]
        DB[db.rs -- pool + migrations]
    end

    subgraph "crates/api -- HTTP layer"
        ROUTER[Router]
        ERRORS[ApiError → HTTP mapping]
        DTOS[Response DTOs]
        HANDLERS[Handlers]
    end

    subgraph "crates/core -- domain (mariner-core)"
        CONFIG[Config system]
        SCANNER[Scanner engine]
        EVENTS[EventBus<br/>domain events]
        SERVICES[Application Services<br/>Browse, Library, Search, Genre, Person]
        MODELS[Models / Repository]
        PROVIDERS[Metadata providers]
        NFO[NFO import/export]
        PROBE[Probe engine<br/>ffprobe]
    end

    subgraph "crates/mariner-bench -- benchmarks"
        BENCH[Scan + enrichment<br/>throughput tool]
    end

    MAIN --> CONFIG
    MAIN --> DB
    MAIN --> ROUTER
    ROUTER --> HANDLERS
    HANDLERS --> SERVICES
    SERVICES --> MODELS
    HANDLERS --> DTOS
    ERRORS --> MODELS
    ERRORS --> PROVIDERS
    ERRORS --> CONFIG
    ERRORS --> SCANNER
    ERRORS --> SERVICES
    SCANNER --> MODELS
    SCANNER --> EVENTS
    MODELS --> PROBE
    PROVIDERS --> MODELS
    BENCH --> SCANNER
    BENCH --> MODELS
    BENCH --> SERVICES
    BENCH --> PROVIDERS

    style MAIN fill:#4a90d9,color:#fff
    style DB fill:#4a90d9,color:#fff
```

**Layer rules (enforced by ADRs):**

| Layer | Allowed | Forbidden |
|-------|---------|-----------|
| `mariner-core` | `thiserror`, `sqlx`, `reqwest` (outbound), domain logic | `anyhow`, `axum`, `tokio` types in public signatures |
| `api` | `axum`, `anyhow` (converted to HTTP errors), `utoipa` | Raw SQL, direct filesystem I/O without `spawn_blocking` |
| `mariner` | Both crates, `tracing-subscriber`, startup wiring | Domain logic, route definitions |

---

## 3. Entity Relationship Diagram

```mermaid
erDiagram
    LIBRARIES {
        TEXT id PK "UUID v7"
        TEXT name UK "unique, human-facing"
        TEXT type "movie | tv | music | other"
        INTEGER created_at
        INTEGER updated_at
    }

    MEDIA_ITEMS {
        TEXT id PK "UUID v7"
        TEXT library_id FK
        TEXT path
        INTEGER size
        INTEGER mtime
        INTEGER missing_since "NULL = present"
        INTEGER created_at
        INTEGER updated_at
    }

    MEDIA_METADATA {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK "1:1, unique"
        TEXT title
        INTEGER year
        INTEGER runtime
        TEXT overview
        TEXT poster_url
        TEXT provider_id
        TEXT provider
        TEXT release_date
        REAL vote_average
        INTEGER vote_count
        TEXT content_rating "free text, e.g. PG-13 / TV-MA"
        INTEGER needs_review "MAR-024: auto-resolved ambiguous match flag"
        INTEGER created_at
        INTEGER updated_at
    }

    METADATA_OVERRIDES {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK
        TEXT field_name
        TEXT override_value
        INTEGER created_at
        INTEGER updated_at
    }

    USERS {
        TEXT id PK "UUID v7"
        TEXT username UK
        TEXT password_hash "PHC format, Argon2id"
        TEXT oidc_subject "OIDC sub claim, nullable"
        TEXT oidc_issuer "OIDC issuer URL, nullable"
        TEXT display_name
        INTEGER is_admin
        INTEGER created_at
        INTEGER updated_at
    }

    USER_FAVORITES {
        TEXT id PK "UUID v7"
        TEXT user_id FK
        TEXT media_item_id FK
        INTEGER created_at
        UNIQUE "(user_id, media_item_id)"
    }

    USERS ||--o{ USER_FAVORITES : "ON DELETE CASCADE"
    MEDIA_ITEMS ||--o{ USER_FAVORITES : "ON DELETE CASCADE"

    PLAYBACK_STATE {
        TEXT id PK "UUID v7"
        TEXT user_id FK
        TEXT media_item_id FK
        REAL position_seconds "fractional"
        REAL duration_seconds "fractional"
        INTEGER completed "≥95% of duration (MAR-025)"
        INTEGER created_at "first-seen, preserved on upsert"
        INTEGER updated_at
        UNIQUE "(user_id, media_item_id)"
    }

    USERS ||--o{ PLAYBACK_STATE : "ON DELETE CASCADE"
    MEDIA_ITEMS ||--o{ PLAYBACK_STATE : "ON DELETE CASCADE"

    SMART_PLAYLISTS {
        TEXT id PK "UUID v7"
        TEXT owner_user_id FK
        TEXT name
        TEXT rules "JSON: [{field, operator, value}], CHECK json_valid"
        TEXT sort_order "bare enum string, NULL = added_desc"
        INTEGER created_at
        INTEGER updated_at
    }

    USERS ||--o{ SMART_PLAYLISTS : "ON DELETE RESTRICT"

    LIBRARIES ||--o{ MEDIA_ITEMS : "ON DELETE RESTRICT"
    TV_SHOWS {
        TEXT id PK "UUID v7"
        TEXT library_id FK
        TEXT title
        TEXT provider_id
        TEXT provider
        INTEGER created_at
        INTEGER updated_at
    }

    TV_SEASONS {
        TEXT id PK "UUID v7"
        TEXT show_id FK
        INTEGER season_number
        TEXT provider_id
        INTEGER created_at
        INTEGER updated_at
    }

    MEDIA_ITEMS ||--o| MEDIA_METADATA : "ON DELETE RESTRICT, 1:1"
    MEDIA_ITEMS ||--o{ METADATA_OVERRIDES : "ON DELETE RESTRICT"
    LIBRARIES ||--o{ TV_SHOWS : "ON DELETE RESTRICT"
    TV_SHOWS ||--o{ TV_SEASONS : "ON DELETE RESTRICT"
    TV_SEASONS ||--o{ MEDIA_ITEMS : "ON DELETE RESTRICT, season_id FK"

    ARTISTS {
        TEXT id PK "UUID v7"
        TEXT name
        TEXT provider_id
        TEXT provider
        INTEGER created_at
        INTEGER updated_at
    }

    ALBUMS {
        TEXT id PK "UUID v7"
        TEXT artist_id FK
        TEXT title
        INTEGER year
        TEXT provider_id
        INTEGER created_at
        INTEGER updated_at
    }

    ARTISTS ||--o{ ALBUMS : "ON DELETE RESTRICT"
    ALBUMS ||--o{ MEDIA_ITEMS : "ON DELETE RESTRICT, album_id FK"

    GENRES {
        TEXT id PK "UUID v7"
        TEXT name UK "unique genre name"
        INTEGER created_at
        INTEGER updated_at
    }

    MEDIA_ITEM_GENRES {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK
        TEXT genre_id FK
        INTEGER created_at
        UNIQUE "(media_item_id, genre_id)"
    }

    GENRES ||--o{ MEDIA_ITEM_GENRES : "ON DELETE CASCADE"
    MEDIA_ITEMS ||--o{ MEDIA_ITEM_GENRES : "ON DELETE CASCADE"

    PEOPLE {
        TEXT id PK "UUID v7"
        TEXT name "not unique, duplicates possible"
        TEXT provider_id
        TEXT headshot_url
        INTEGER created_at
        INTEGER updated_at
    }

    MEDIA_ITEM_CAST {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK
        TEXT person_id FK
        TEXT character_name "nullable"
        INTEGER billing_order
        INTEGER created_at
        UNIQUE "(media_item_id, person_id, character_name)"
    }

    MEDIA_ITEM_CREW {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK
        TEXT person_id FK
        TEXT job "e.g. Director, Writer"
        INTEGER created_at
        UNIQUE "(media_item_id, person_id, job)"
    }

    PEOPLE ||--o{ MEDIA_ITEM_CAST : "ON DELETE CASCADE"
    MEDIA_ITEMS ||--o{ MEDIA_ITEM_CAST : "ON DELETE CASCADE"
    PEOPLE ||--o{ MEDIA_ITEM_CREW : "ON DELETE CASCADE"
    MEDIA_ITEMS ||--o{ MEDIA_ITEM_CREW : "ON DELETE CASCADE"

    MEDIA_TECHNICAL_INFO {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK "1:1, unique"
        TEXT container
        TEXT video_codec
        TEXT audio_codec
        INTEGER resolution_width
        INTEGER resolution_height
        REAL duration_seconds "fractional"
        INTEGER created_at
        INTEGER updated_at
    }

    MEDIA_AUDIO_TRACKS {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK
        INTEGER track_index
        TEXT codec
        TEXT language "nullable"
        INTEGER channels
        INTEGER created_at
        UNIQUE "(media_item_id, track_index)"
    }

    MEDIA_SUBTITLE_TRACKS {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK
        INTEGER track_index
        TEXT codec
        TEXT language "nullable"
        INTEGER created_at
        UNIQUE "(media_item_id, track_index)"
    }

    SUBTITLES {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK
        TEXT language "nullable"
        TEXT format "srt|ass|vtt|raw codec"
        TEXT source "embedded|external"
        INTEGER forced
        INTEGER is_default
        INTEGER track_index "embedded only"
        TEXT file_path "extracted/sidecar, nullable"
        TEXT converted_path "WebVTT cache, nullable"
        INTEGER created_at
        INTEGER updated_at
        UNIQUE "(media_item_id, source, track_index)"
    }

    MEDIA_ITEMS ||--o| MEDIA_TECHNICAL_INFO : "ON DELETE CASCADE, 1:1"
    MEDIA_ITEMS ||--o{ MEDIA_AUDIO_TRACKS : "ON DELETE CASCADE"
    MEDIA_ITEMS ||--o{ MEDIA_SUBTITLE_TRACKS : "ON DELETE CASCADE"
    MEDIA_ITEMS ||--o{ SUBTITLES : "ON DELETE CASCADE"

    TRICKPLAY_DATA {
        TEXT id PK "UUID v7"
        TEXT media_item_id FK "1:1, unique"
        INTEGER frame_count
        INTEGER interval_seconds
        INTEGER thumb_width
        INTEGER thumb_height
        INTEGER tile_columns
        INTEGER tile_rows
        TEXT sprite_path
        TEXT manifest_json "inline JSON array"
        INTEGER source_mtime "freshness guard"
        INTEGER created_at
        INTEGER updated_at
    }

    MEDIA_ITEMS ||--o| TRICKPLAY_DATA : "ON DELETE CASCADE, 1:1"

    SHARE_TOKENS {
        TEXT token PK "UUID v4, unguessable"
        TEXT scope_type "library | item (CHECK)"
        TEXT library_id FK "scope = library (exactly one of pair)"
        TEXT item_id FK "scope = item (exactly one of pair)"
        TEXT created_by FK "admin that issued the token"
        INTEGER created_at
        INTEGER expires_at "NULL = never expires"
        INTEGER revoked_at "NULL = active; set = dead immediately"
        CHECK "scope_type ↔ exactly one of library_id/item_id"
    }

    USERS ||--o{ SHARE_TOKENS : "ON DELETE CASCADE, created_by"
    LIBRARIES ||--o{ SHARE_TOKENS : "ON DELETE RESTRICT, library_id"
    MEDIA_ITEMS ||--o{ SHARE_TOKENS : "ON DELETE RESTRICT, item_id"
```

**Key schema decisions:**
- **Every id is a UUID v7** (`TEXT`), generated application-side and bound into every `INSERT` — SQLite never mints ids. UUIDs are unguessable and collision-free across concurrent writers and restarts, eliminating the enumeration and race-condition surface of AUTOINCREMENT integers.
- All timestamps are Unix epoch seconds (`INTEGER`), not ISO 8601 strings.
- `ON DELETE RESTRICT` everywhere -- no silent cascading deletes.
- `metadata_overrides` stores manual edits in a **separate table** from provider data. Overriding a field never overwrites the provider's original value -- it layers on top.
- `missing_since` on `media_items` implements soft-delete: files that disappear from disk are marked, not deleted. If they reappear, the flag is cleared.
- `media_items` stays the single source of truth for files -- TV episodes reuse the same table with `season_id`/`episode_number` populated (MAR-017). No separate `episodes` table.
- **OIDC SSO:** `users.oidc_subject` and `users.oidc_issuer` link Mariner accounts to external identity providers, with a partial unique index `idx_users_oidc_identity ON (oidc_issuer, oidc_subject) WHERE oidc_subject IS NOT NULL` preventing duplicate OIDC account linking.
- `TV_SHOWS` and `TV_SEASONS` are logical groupings populated by the enrichment pipeline (MAR-024), not by the scanner.
- A partial unique index on `media_items(season_id, episode_number) WHERE season_id IS NOT NULL` prevents two files claiming the same episode slot within a season.
- `media_items.library_id` and `media_items.season_id → tv_seasons.show_id → tv_shows.library_id` are expected to be consistent (both point to the same library). This invariant is enforced by the enrichment pipeline (MAR-024) -- not by the schema itself -- since the scanner creates items with `season_id = NULL` and enrichment sets both fields in the same library context.
- `ARTISTS` and `ALBUMS` are logical groupings populated by the enrichment pipeline (MAR-024), not by the scanner.
- **Genres attach at the `media_item_id` level uniformly** (MAR-019), not at the show level for TV. The alternative (genre on `tv_shows.id` for TV + `media_item_id` for movies -- a polymorphic join) was rejected because it branches every genre query on media type. The accepted trade-off is real redundancy (a show's genre duplicated across every episode row) for one uniform join path.
- **CASCADE on join tables:** `collection_items` (MAR-016) and `media_item_genres` (MAR-019) use `ON DELETE CASCADE` -- a deliberate exception to the RESTRICT-everywhere default. Losing a join-row when the parent or child is deleted is not meaningful data loss.
- **Favorites/watchlist (MAR-022):** `user_favorites` is a pure (user, item) marker table backing the "+ Add to Watchlist" UI. Both FKs use `ON DELETE CASCADE` -- deliberately different from `collections.owner_user_id`'s `RESTRICT` (MAR-016). A collection has its own identity worth preserving (a name, a curated order) even if its owner is deleted, which is why MAR-016 chose RESTRICT; a favorite is not an independent entity, so cascading it away when either side disappears loses nothing worth preserving. `UNIQUE(user_id, media_item_id)` prevents duplicate entries; `idx_user_favorites_media_item_id` covers reverse item→user lookups and the FK check scan on item deletion (the UNIQUE index has `user_id` as its leftmost column).
- **Playback resume state (MAR-025):** `playback_state` holds one row per (user, media_item) pair -- the "where did this user leave off" record that streaming tasks (MAR-027 onward) write to via periodic player updates (upsert, not an append log). Both FKs use `ON DELETE CASCADE` -- the same deliberate exception to ADR-011 as MAR-022's favorites: a resume position has no identity of its own. `position_seconds`/`duration_seconds` are REAL (fractional, consistent with `media_technical_info`). Business thresholds live in `PlaybackService`: position updates below 5% of duration create no row (ignore floor -- brief opens don't clutter continue-watching); updates at/above 95% flip `completed` (credits-skipping convention) and the row drops out of continue-watching (which is `completed = 0` + SQL-pushed floor, ordered `updated_at DESC`). "Next up" resolves the next episode after a completed one -- same season, falling back to the next season. Single-owner default until MAR-033/034: `user_id` is the `owner` account created at first run. API endpoints deferred (same pattern as MAR-016/022).
- **Smart playlists (MAR-026):** `smart_playlists` is a saved query, not a snapshot -- `rules` (a JSON array of `{field, operator, value}` clauses, AND-combined; schema-level `CHECK (json_valid(rules))`) is evaluated against the current DB state on every read, so playlists always reflect live library state (no materialization). `owner_user_id` uses `ON DELETE RESTRICT` -- same rationale as MAR-016's collections: a playlist has identity (a name, a saved query) worth preserving; contrast favorites/playback_state which CASCADE as pure (user, item) markers. `sort_order` is result-level ordering stored as a bare enum string (`added_desc` default, `added_asc`, `rating_desc`, `rating_asc`, `year_desc`, `year_asc`, `title_asc`) applied as SQL `ORDER BY` with `NULLS FIRST/LAST` (SQLite ≥ 3.30; bundled 3.51.3). Supported rule fields: `genre` (multi-value in/not_in via `EXISTS` -- never a JOIN, so an item tagged with two matching genres appears once), `year`/`rating` (comparisons; NULL values never match), `added_within_days` (sliding window against the read-time clock), `watched` (owner-scoped `completed = 1` in `playback_state`; partial progress counts as unwatched), `library_type`, `title` (LIKE substring -- the MAR-015 reuse). Unknown rule fields/operators are rejected at create-time by serde + service validation -- invalid rules never reach the DB. Evaluation runs in `SmartPlaylistService::evaluate` → a single parameterized `QueryBuilder` query (count + page) → `enrich_items` (full API surface: CRUD + `GET /items` evaluation). AND-only combination and no FTS5 are deliberate v1 decisions; nested boolean groups, materialization, and rule sharing are deferred.
- **Known simplification:** No disc-number support in v1. Multi-disc albums with colliding track numbers (two discs each with "track 1") are unhandled. No `UNIQUE(album_id, track_number)` constraint -- would incorrectly reject multi-disc albums.
- `media_items` stays the single source of truth for files -- music tracks reuse the same table with `album_id`/`track_number` populated (MAR-018). No separate `tracks` table.
- Compilation/various-artists albums are unhandled in v1.
- **Guest sharing (MAR-036):** `share_tokens` holds one row per admin-issued share link -- a token is scoped to **exactly one library or one media item** (schema `CHECK`), carries its own `expires_at` (NULL = never), and can be revoked before that expiry via `revoked_at` (revocation is independent of expiry -- the "oops, shared the wrong thing" case). The token is a UUID v4 generated by `ShareService`, never derived from the scope id. `created_by` uses `ON DELETE CASCADE` (tokens die with the admin, like sessions); the scope FKs use `ON DELETE RESTRICT` (no silent token invalidation). Guest access is stateless -- no guest accounts, no `playback_state` rows; every guest request validates the token fresh: `revoked_at IS NULL` AND (`expires_at IS NULL` OR `expires_at > unixepoch()`).
- **Index discipline (2026-07-30):** No explicit single-column index is created when that column is already the leftmost column of a UNIQUE constraint (SQLite's implicit UNIQUE index covers the lookup). Redundant indexes removed: `idx_media_items_library_id`, `idx_media_metadata_media_item_id`, `idx_metadata_overrides_media_item_id`, `idx_collection_items_collection_id`, `idx_tv_seasons_show_id`. Missing indexes added: `idx_media_items_missing_since` (present-vs-missing filtering), `idx_media_items_album_id` (music browsing FK lookups), and `idx_media_item_genres_genre_id` (reverse genre→item lookups).
- **Cast & crew (MAR-020):** `people`, `media_item_cast`, and `media_item_crew` tables. CASCADE on both FK sides in join tables -- same deliberate exception pattern as MAR-016/MAR-019. No UNIQUE on `people.name` -- different actors can share names (dedup via provider_id). Same person can play multiple characters (different character_name rows) and hold multiple crew roles (different job rows) on the same item. Cast/crew attach at the `media_item_id` level uniformly, same convention as genres.
- **Technical probing (MAR-021):** `media_technical_info` (1:1 with `media_items`) plus `media_audio_tracks`/`media_subtitle_tracks` hold ffprobe probe results -- file-level summary fields (container, primary video/audio codec, resolution, fractional duration) and one row per audio/subtitle stream, stored relationally so track queries don't require JSON deserialization. CASCADE on all three FKs -- probe data is derived from the file and meaningless without it (same exception pattern as MAR-016/019/020). Re-probing upserts the summary row and replaces track rows -- never duplicates. Summary/track columns are nullable (music has no video stream; ffprobe may omit fields). **Probing is not inline with scanning** -- it runs as a step of MAR-024's enrichment pipeline, keeping the fast local scan (MAR-004/005) untouched. **Probing is decoupled from metadata success (2026-08-01):** `enrich_library` probes every processed item regardless of whether provider metadata succeeded -- ffprobe is local and a metadata miss must not leave an item unprobed. The probe runner is injectable (`ProbeRunner` trait, default `FfprobeRunner`); probe outcomes are counted in `EnrichmentReport` (`items_probed` / `probe_failed`). A probe-if-missing guard skips unchanged files (stored probe `updated_at` ≥ file `mtime`), so bulk re-runs do not re-spawn ffprobe per item.
- **Subtitles (MAR-030):** `subtitles` holds one row per servable subtitle track -- embedded streams (probed via ffprobe, with `forced`/`is_default` from the stream disposition) and co-located sidecar files (`.srt`/`.ass`/`.vtt` matching the media stem, optional language suffix like `Movie.en.srt`, optional `forced` marker). CASCADE on the FK -- a track row is derived from a specific file. **Discovery, extraction, and conversion are all on-demand** (first `GET /items/{id}/subtitles` triggers discovery, cached in the table; first serve extracts embedded tracks and converts SRT/ASS → WebVTT via ffmpeg, cached under `subtitles.cache_dir` -- default `./data/subtitles`, never in the media directory) -- kept out of scanning/enrichment for the same reason as probing: most tracks are never requested. Native-VTT sources pass through without invoking ffmpeg. `format` stores the normalized name (`srt`/`ass`/`vtt`) or the raw codec for non-convertible formats (`hdmv_pgs_subtitle` bitmap subs -- listed but rejected at serve time with 422). Sidecar language parsing is best-effort (full ISO 639-1 two-letter + curated common three-letter codes, lowercased; unrecognized suffixes store `NULL`, never a guess). **ASS styling is lossy-converted** to plain WebVTT cues -- a documented v1 limitation.
- **Trickplay thumbnails (MAR-044):** `trickplay_data` holds one row per media item (1:1) -- the sprite sheet JPEG path (relative to the configured `[trickplay] cache_dir`) and an inline JSON manifest mapping frame timestamp to grid position. CASCADE on the FK -- sprite data is derived from the file and meaningless without it. **Generation runs during enrichment, not on-demand** -- a deliberate divergence from the MAR-021/030 on-demand pattern (rationale: near-100% eventual use; first-seek stall is worse UX than a slightly longer enrichment pass). The freshness guard compares `source_mtime` against the source file's mtime, same pattern as probing. Generation reads `duration_seconds` from `media_technical_info` (must be probed first), computes frame count and grid layout, then spawns ffmpeg with the `fps` + `scale` + `tile` filter. The manifest is built mathematically from the generation parameters -- no separate manifest file. Configurable via `[trickplay]`: `cache_dir`, `interval_seconds` (default 10), `thumb_width`/`thumb_height` (320×180), `tile_columns` (10). Served via `GET /items/:id/trickplay` (manifest JSON) and `GET /items/:id/trickplay/sprite.jpg` (JPEG sprite with 24h cache). 404 when not generated, 503 when the service is not configured.
- **Activity feed (MAR-048):** `activity_feed` is an append-only log of domain events -- `event_name` (stable name), `event_data` (the JSON-serialized event, self-describing via its `event` field), and `created_at`. No FKs (events reference items/users that may be soft-deleted) and no updates, ever. Retention is enforced by the background prune task, not by the write path: entries older than 30 days OR beyond the newest 10 000 rows are deleted hourly (ADR-011 -- window and cap stated explicitly).
- **Webhook configs (MAR-048):** `webhook_configs` holds one row per admin-defined webhook destination -- `url`, `event_types` (JSON array of event-name strings; the catalog grows over time so unknown names are stored, not rejected), `created_by` (FK to `users`, `ON DELETE CASCADE` -- configs die with the admin who created them), and an `enabled` flag. The event-type filter runs in Rust after fetching enabled rows (admin-sized table, a SQL `json_each` join would be premature). `created_by` CASCADE is the same exception pattern as sessions/share tokens (an admin's configs are meaningless without them).

---

## 4. Metadata Resolution Flow

This is the most architecturally significant data path -- how a raw file on
disk becomes a fully enriched API response. Note that metadata enrichment
from external providers is **not yet wired into an automated pipeline**;
the providers exist and are tested, but the scanner does not call them
during a scan. Enrichment will be triggered by a future task.

```mermaid
sequenceDiagram
    participant Disk as Filesystem
    participant Scan as Scanner
    participant DB as SQLite
    participant API as HTTP Handler
    participant Client

    Note over Scan,DB: Phase 1 -- Scan (filesystem → DB only)

    Scan->>DB: Preload existing paths + metadata into HashMap
    Scan->>Disk: Walk directory tree (async tokio::fs)
    Disk-->>Scan: File paths, sizes, mtimes
    Scan->>Scan: Compare against preloaded state

    alt New file
        Scan->>DB: INSERT batch (single transaction)
    else Changed (size/mtime differs)
        Scan->>DB: UPDATE size/mtime (metadata untouched)
    else Unchanged
        Scan->>Scan: Skip (counted)
    else Disappeared
        Scan->>DB: SET missing_since = now
    else Reappeared
        Scan->>DB: CLEAR missing_since
    end

    Note over API,Client: Phase 2 -- API request (read-time merge of DB rows)

    Client->>API: GET /api/v1/items/{id}
    API->>DB: Fetch media_item row
    API->>DB: Fetch media_metadata (provider data)
    API->>DB: Fetch metadata_overrides (manual edits)
    API->>API: Layer overrides on top of provider values
    API-->>Client: ItemResponse with effective metadata
```

**How metadata gets into the DB:** the scanner populates `media_items` only.
`media_metadata` rows are inserted by the **enrichment pipeline** (MAR-024 --
`EnrichmentService`), which queries metadata providers, resolves ambiguous
matches, and populates all related tables (genres, cast/crew, TV show/season
linkage, artist/album linkage, technical probe data). `metadata_overrides`
rows are inserted via the manual `apply_override` repository function (MAR-012).

**The override layering rule:** effective values are computed as
`override_value OR provider_value OR NULL`, field by field. Provider data
is never mutated by an override -- this is verified by the cross-table
integration test `metadata_override_does_not_destroy_provider_values`.

---

## 5. Request Lifecycle

```mermaid
sequenceDiagram
    participant Client
    participant Tower as Middleware Stack
    participant Router as Axum Router
    participant Handler as Route Handler
    participant Svc as Application Service (core/services)
    participant Repo as Repository (models/)
    participant DB as SQLite

    Client->>Tower: HTTP request
    Tower->>Tower: CORS headers (permissive)
    Tower->>Tower: Trace (log method, path, status, duration)
    Tower->>Router: Routed to /api/v1/*

    Router->>Handler: Extract State(Service) + Path/Query params

    alt Happy path
        Handler->>Svc: One service call (one business capability)
        Svc->>Repo: find_by_id / find_all / effective_metadata_batch
        Repo->>DB: sqlx::query_as! (compile-time checked)
        DB-->>Repo: Row(s)
        Repo-->>Svc: Domain struct(s)
        Svc-->>Handler: Domain result (EnrichedItem, *WithCount, ...)
        Handler->>Handler: DTO::from_*(&domain) constructor
        Handler-->>Client: 200 JSON (ItemResponse, LibraryResponse, ...)
    else Not found
        Repo-->>Svc: ModelError::*NotFound
        Svc-->>Handler: ServiceError::Repository(...)
        Handler-->>Client: 404 { "code": "not_found", "message": "..." }
    else Server error
        Repo-->>Svc: ModelError::DatabaseError
        Svc-->>Handler: ServiceError::Repository(...)
        Handler-->>Client: 500 { "code": "internal_server_error", "message": "internal server error" }
    end
```

**Error propagation** is automatic -- handlers never construct HTTP responses manually. `ApiError` implements `From<ModelError>`, `From<ProviderError>`, `From<ScanError>`, `From<ConfigError>`, and `From<ServiceError>` (the latter decomposes to the wrapped `ModelError` mapping), so the `?` operator converts any internal error to the correct HTTP status code and JSON body. Adding a new error variant to any mapped type produces a **compile-time exhaustiveness error** in `ApiError::into_response()` -- missing mappings are caught before they reach production.

**OIDC SSO routes:**
- `GET /api/v1/auth/oidc/login` -- Redirects to the OIDC provider's authorization endpoint; returns 503 if OIDC is not configured.
- `GET /api/v1/auth/oidc/callback` -- Handles the callback: verifies the ID token, looks up or auto-provisions a user, creates a Mariner session, and redirects to `/`.

**Services:** Application services in `crates/core/src/services/` each own one business capability per ADR-027, including `OidcService` which manages the OIDC Authorization Code flow (provider discovery, auth URL construction, callback verification, and user auto-provisioning).

**Domain-event fan-out (MAR-048):** every publisher (scanner, enrichment, stream routes) emits events onto the shared `EventBus`. Four subscribers run in registration order: `LoggingSubscriber` (structured logs), `SseSubscriber` (serializes the event and pushes it onto a `tokio::sync::broadcast` channel, capacity 1024), `WebhookSubscriber` (queries enabled webhook configs for the event name and spawns one fire-and-forget delivery task per URL -- bounded retry: 3 retries, 1s → 4s → 16s backoff, then dropped), and `ActivityFeedSubscriber` (persists the serialized event into `activity_feed`; failures are logged, never propagated to the publisher). Subscribers are registered in `main.rs` **before** the enrichment service is constructed, because enrichment clones the bus and an earlier clone would miss later registrations. The SSE endpoint (`GET /api/v1/events`) subscribes one receiver per connected client to the broadcast channel; a client that lags beyond the buffer receives an `error` event and the stream closes (reconnect to resume). The broadcast channel is the shared real-time bridge that MAR-049 (party mode), MAR-058 (presence), and MAR-075 (Chromecast) build on.

---

## 6. Metadata Provider Architecture

```mermaid
graph TD
    GATEWAY[Gateway<br/>configurable per-library-type<br/>pipeline]

    subgraph Match[Match Providers]
        TMDB[TmdbProvider<br/>Bearer token auth]
        TVDB[TvdbProvider<br/>Login → JWT, auto-refresh]
        MB[MusicBrainzProvider<br/>no auth, 1 req/s]
        ITUNES[ItunesProvider<br/>no auth, ~20/min]
        STUB[StubProvider<br/>canned in-memory data]
    end

    subgraph Enrichers[Field Enrichers]
        WIKI[WikipediaEnricher<br/>no auth, 1 req/s etiquette]
    end

    GATEWAY --> Match
    GATEWAY --> Enrichers

    HTTP[build_http_client<br/>shared reqwest::Client<br/>30s timeout, rustls-tls]

    TMDB --> HTTP
    TVDB --> HTTP
    MB --> HTTP
    ITUNES --> HTTP
    WIKI --> HTTP

    NFO[NFO import/export<br/>standalone functions<br/>NOT a provider impl]

    style GATEWAY fill:#1565c0,color:#fff
    style NFO fill:#e65100,color:#fff
```

**Why NFO is not a provider:** NFO files are sidecar XML that live next to the media file. The provider trait's search-by-query shape doesn't fit this pattern. NFO is a pair of free functions (`import`, `export`) + a path helper (`nfo_path_for`) that runs before the gateway.

**MAR-037 gateway:** The `Gateway` struct resolves metadata by walking a configurable per-library-type pipeline. Match providers are tried in order (fall-through on `NotFound`/empty only), then field enrichers run on the result (best-effort). See `crates/core/src/metadata/gateway.rs`.

**Traits:** `MatchProvider`, `FieldEnricher`, `ArtworkFetcher` in `crates/core/src/metadata/traits.rs`. `RateLimit` config struct declares per-provider limits used by the `RateLimiter` (`crates/core/src/metadata/pacing.rs`).

**MAR-024 enrichment data:** `ProviderMetadata` was extended with `genres` (`Vec<ProviderGenre>`), `cast` (`Vec<ProviderCastMember>`), `crew` (`Vec<ProviderCrewMember>`), `seasons` (`Vec<ProviderSeason>`), and `artist_credits` (`Vec<ProviderArtistCredit>`). All providers populate these from their respective APIs (TMDb: `append_to_response=credits`; TVDb: extended records; MusicBrainz: `inc=tags`).

**External provider research:** [`docs/metadata-provider.md`](metadata-provider.md) is the verified survey of the whole provider universe (free tiers, key requirements, rate limits, doc URLs, recommendations) -- consult it before adding any new provider.

**MAR-037 provider gateway:** The hardcoded precedence in `EnrichmentService::search_and_fetch` has been replaced by a configurable `Gateway`. Providers are split into three sibling traits:

- **`MatchProvider`** -- search → id → fetch_details. First successful match wins.
  Fall-through on `NotFound`/empty results only (preserves MAR-024 semantics).
- **`FieldEnricher`** -- given matched metadata, adds optional fields (overview,
  ratings, tags). Always runs, best-effort. Must not clobber match-provider fields.
- **`ArtworkFetcher`** -- future path for image downloads.

The gateway is configured via `[providers]` in `mariner.toml` with per-library-type
ordered lists. Per-provider API keys come from env vars (`MARINER_PROVIDERS__*`)
or TOML file. Keyless providers (MusicBrainz, iTunes, Wikipedia) ship enabled by
default.

**Enrichment pipeline (MAR-024, MAR-037):** `EnrichmentService` orchestrates the flow:
filename parsing → NFO-first check → **gateway match** (configurable per-library-type
pipeline: Movie=[TMDb→Wikipedia], TV=[TVDb→TMDb→Wikipedia],
Music=[MusicBrainz→iTunes→Wikipedia]) → metadata write → linked table population
→ technical probing → event publish.

Key architectural decisions:
- **Transaction boundaries:** All DB writes inside `enrich_item` happen within
  a single `BEGIN/COMMIT` -- a crash mid-enrichment rolls back, leaving no
  partial state.
- **Clear-before-write:** Genre, cast, and crew write helpers `DELETE` existing
  entries for the item before inserting new provider data. Combined with the
  transaction, re-enrichment of `needs_review=true` items is idempotent.
- **Rate-limit queue placement:** The `EnrichmentQueue` semaphore is acquired
  inside `enrich_item` (around network I/O), not in `enrich_library`. Both
  direct calls and bulk runs benefit from throttling.
- **Bulk enrichment:** `enrich_library` finds enrichable items via
  `find_enrichable_by_library_id` (LEFT JOIN SQL pushdown), processes each
  with a 120s per-item timeout, `Arc<AtomicBool>` cancellation, and publishes
  `BulkEnrichmentProgress` domain events per interval.
- **Probe decoupling (2026-08-01):** Technical probing moved out of
  `enrich_item`'s success path into `enrich_library`, running for every
  processed item (success, failure, or timeout) outside the per-item timeout.
  A metadata miss no longer skips the probe. Probe-if-missing: files whose
  stored probe `updated_at` is ≥ their `mtime` are not re-probed on bulk
  re-runs. `EnrichmentReport` gains `items_probed` / `probe_failed`; the
  probe executable is injectable via the `ProbeRunner` trait for tests.
- **ProbeService extraction (2026-08-01):** Probing is now a dedicated
  service (`crates/core/src/services/probe.rs`, ADR-027) rather than a
  private method of `EnrichmentService`. `enrich_library` collects probe
  inputs during its metadata phase, then hands them to
  `ProbeService::probe_batch` as a parallel batch -- a `Semaphore(8)` gates
  concurrent ffprobe spawns (8 is a production-safe balance for
  SSD/HDD/NAS), with a 30s per-probe timeout against hung mounts. The
  batch returns a `ProbeBatchReport` (`probed` / `already_fresh` /
  `failed`, plus per-file `failures: Vec<ProbeFailure>` with path and
  reason) merged into `EnrichmentReport` (`items_probed` /
  `probe_failed`, `probe_failures`, plus `probe_elapsed` wall time so the
  metadata and probe phases can be measured separately). `ProbeBatchProgress`
  domain events (ADR-025) give subscribers live visibility into the
  otherwise-silent probe phase.
- **Trickplay sprite generation (MAR-044):** `enrich_library` runs a
  third phase after probing: trickplay sprite sheet generation via ffmpeg.
  Trickplay runs **during enrichment, not on-demand** — a deliberate
  divergence from the probe/subtitle on-demand-then-cache pattern
  (rationale: near-100% eventual use; the visible seek-bar stall on first
  seek is worse UX than a longer enrichment pass). Generation reads
  `duration_seconds` from `media_technical_info` (must be probed first),
  spawns ffmpeg with the `fps` + `scale` + `tile` filter to produce a JPEG
  sprite sheet, and stores the result in `trickplay_data` with an inline
  JSON manifest. A freshness guard compares source mtime against the stored
  `source_mtime` — unchanged files skip generation on re-runs. Generation
  gated by a `Semaphore(2)` inside `TrickplayService` (CPU+disk intensive)
  and launched via async `tokio::process::Command` (ADR-016 compliant). When configured, the trickplay
  service is injected into both `AppState` (for the API serve endpoints) and
  `EnrichmentService` (for the generation phase). `EnrichmentReport` gains
  `items_trickplay_generated` / `trickplay_failed` / `trickplay_failures` /
  `trickplay_elapsed`.
- **Batch write optimisation (2026-08-01):** Genre, cast, and crew write helpers
  use batch repository operations (`find_by_names`, `insert_batch`,
  `tag_items_batch`, `credit_as_cast_batch`, `credit_as_crew_batch`) via
  `sqlx::QueryBuilder`. Each helper reduces to 4 queries regardless of entity
  count: DELETE clear + SELECT lookup + INSERT batch (new entities) + INSERT
  batch (junction rows). For a typical TMDb response (15 cast + 5 crew + 3
  genres), this replaces ~50 sequential queries with 4.
- **Benchmark integration (2026-08-01):** `crates/mariner-bench` now supports
  `--enrich` (stub mode for pipeline overhead) and `--enrich --live` (real
  providers) with live progress via `BulkEnrichmentProgress` subscriber.
  See `docs/benchmarks.md` for recorded runs and methodology.
- **Provider fallback correctness:** TVDb→TMDb fallback only activates on
  `NotFound`/empty results, NOT on `ProviderFailure` (network errors).
  Verified by `tv_fallback_does_not_trigger_on_provider_failure` test.

**Provider ID format** (encodes media type in the prefix):
| Provider | Movie prefix | TV prefix | Music prefix |
|----------|-------------|-----------|--------------|
| TMDb | `tmdb-movie-{id}` | `tmdb-tv-{id}` | -- |
| TVDb | `tvdb-movie-{id}` | `tvdb-tv-{id}` | -- |
| MusicBrainz | -- | -- | `mb-music-{mbid}` |
| iTunes | -- | -- | `itunes-music-{id}` |
| Stub | `stub-movie-{name}` | `stub-tv-{name}` | -- |

---

## 7. Scanner Architecture (Two-Phase)

```mermaid
flowchart TD
    START([ScannerService::scan_library called]) --> VALIDATE{root_path.is_dir?}
    VALIDATE -->|no| ERR([ScanError::InvalidLibraryPath])
    VALIDATE -->|yes| PRELOAD[Preload DB state<br/>HashMap path → ScanPreload]

    PRELOAD --> PHASE1

    subgraph PHASE1["Phase 1: Filesystem walk (no DB I/O)<br/>private walker module (ADR-023)"]
        WALK[Iterative DFS with Vec stack<br/>tokio::fs::read_dir<br/>Symlink-loop detection via canonicalize]
        FILTER[Extension filter per library type<br/>Skip hidden files/dirs<br/>Collect ScannedFile structs in Vec]
        WALK --> FILTER
    end

    PHASE1 --> PHASE2

    subgraph PHASE2["Phase 2: Batch DB operations"]
        COMPARE[Compare ScannedFile vs Preloaded]
        COMPARE --> NEW[to_insert Vec]
        COMPARE --> CHANGED[to_update Vec]
        COMPARE --> REAPP[reappeared_ids Vec]
        COMPARE --> SKIPPED[files_skipped++]
        COMPARE --> MISSING[Compute missing = preloaded − seen]
        NEW --> BATCH[insert_batch<br/>single transaction]
        CHANGED --> BATCH2[update_size_mtime_batch]
        REAPP --> BATCH3[clear_missing_batch]
        MISSING --> BATCH4[mark_missing_batch]
    end

    BATCH --> REPORT([ScanReport])
    BATCH2 --> REPORT
    BATCH3 --> REPORT
    BATCH4 --> REPORT
```

**Performance characteristics (measured on real hardware):**
- 6 193 files scanned in 48 ms (127k files/sec) -- cold start
- 6 193 files validated in 44 ms -- incremental (change detection)
- Decoupling filesystem I/O from database I/O eliminates per-row fsync overhead
- Preloaded `HashMap` provides O(1) lookup per file during the walk

---

## 8. Configuration Resolution

```mermaid
flowchart TD
    DEFAULT["1. Built-in defaults<br/>Config::default()"]
    FILE{"2. mariner.toml exists?"}
    ENV["3. MARINER_* env vars"]

    DEFAULT --> FILE
    FILE -->|yes| MERGE[merge: whole-struct assignment]
    FILE -->|no| ENV
    MERGE --> ENV
    ENV --> FINAL[Final Config]

    style DEFAULT fill:#37474f,color:#fff
    style FINAL fill:#2e7d32,color:#fff
```

Three layers, each overriding the previous:

| Layer | Source | Example |
|-------|--------|---------|
| 1 | Hardcoded defaults | `port = 7797`, `bind_address = 127.0.0.1`, `subtitles.cache_dir = ./data/subtitles` |
| 2 | `mariner.toml` (optional) | `libraries = ["/media/movies"]` |
| 3 | `MARINER_*` env vars | `MARINER_SERVER__PORT=8080`, `MARINER_SUBTITLES__CACHE_DIR=/var/cache/mariner/subtitles` |

Nested keys use double-underscore (`__`) as separator. Semicolon (`;`) is the list delimiter for `MARINER_LIBRARIES` (colon `:` would break Windows drive letters). An explicit path to a missing config file is an error; an absent default file is silently skipped.

**`[oidc]` section** (optional -- OIDC is disabled when absent):

| Field | Type | Default | Description |
|-------|------|---------|-------------|
| `issuer_url` | `String` | -- | The IdP's issuer URL (e.g. `https://accounts.google.com`) |
| `client_id` | `String` | -- | OAuth 2.0 client ID |
| `client_secret` | `String` | -- | OAuth 2.0 client secret |
| `redirect_uri` | `String` | `http://localhost:7797/api/v1/auth/oidc/callback` | The registered callback URI |
| `auto_provision` | `bool` | `true` | When true, first-time OIDC users automatically get a standard Mariner account |

---

## 9. Error Architecture

```mermaid
graph TD
    subgraph core["core crate (thiserror enums)"]
        ME[ModelError]
        PE[ProviderError]
        SE[ScanError]
        CE[ConfigError]
        SVE[ServiceError<br/>wraps ModelError]
    end

    subgraph api["api crate"]
        AE["ApiError enum
        (5 variants, each From-lower-error)"]
        IR["IntoResponse impl
        (exhaustive match on every sub-variant)"]
    end

    ME -->|"From impl"| AE
    PE -->|"From impl"| AE
    SE -->|"From impl"| AE
    CE -->|"From impl"| AE
    SVE -->|"From impl, decomposed to ModelError"| AE

    AE --> IR
    IR --> CLIENT["4xx responses
    full detail in message body"]
    IR --> SERVER["5xx responses
    generic message, detail logged server-side"]

    style AE fill:#b71c1c,color:#fff
    style IR fill:#b71c1c,color:#fff
    style CLIENT fill:#ff9800,color:#000
    style SERVER fill:#d32f2f,color:#fff
```

**HTTP status code mapping:**

| Internal error | HTTP status | JSON `code` |
|---------------|-------------|-------------|
| `*NotFound` | 404 | `not_found` |
| `InvalidLibraryType`, `InvalidFieldName`, `InvalidFieldValue` | 422 | `unprocessable_entity` |
| `InvalidCredentials` | 401 | `unauthorized` |
| `AmbiguousMatch` | 409 | `conflict` |
| `ProviderFailure` | 502 | `bad_gateway` |
| `RateLimited` | 429 | `too_many_requests` |
| `PinLocked` (MAR-034 -- PIN lockout) | 429 | `too_many_requests` |
| `DatabaseError`, `FsError`, `Internal` | 500 | `internal_server_error` |
| `FileNotFound` (config) | 404 | `not_found` |
| `ParseError`, `InvalidEnvVar` | 422 | `unprocessable_entity` |
| `RegistrationClosed` | 403 | `forbidden` |
| `InsufficientPermissions` | 403 | `forbidden` |
| `ShareTokenNotFound`, `ShareTokenExpired`, `ShareTokenRevoked` (MAR-036) | 401 | `unauthorized` |
| `ShareTokenScopeMismatch` (MAR-036 -- valid token used outside its scope) | 403 | `forbidden` |
| `WebhookConfigNotFound` (MAR-048) | 404 | `not_found` |
| `WebhookError::InvalidUrl` (MAR-048) | 422 | `unprocessable_entity` |
| `WebhookError::InvalidEventTypes` (MAR-048) | 422 | `unprocessable_entity` |

**Startup dependency check (MAR-040):** before the server starts, the
binary verifies `ffmpeg` and `ffprobe` resolve on `PATH`
(`mariner_core::external::check_external_tools`). If either is missing it
prints a plain-language banner naming the missing tools and the install
options, then exits non-zero -- never a panic and never a cryptic
subprocess failure later. This is a process-level check, not an HTTP
error: the binary refuses to boot on a misconfigured host. The two
binaries are required (probing MAR-021, transcoding MAR-028/029,
subtitles MAR-030, HLS MAR-031) and deliberately not vendored in the
single-binary distribution -- see `docs/single-binary.md` for the
licensing rationale.

---

## 10. Repository Pattern (ADR-014, ADR-023)

Each entity is a subdirectory with three source files plus tests (ADR-023):

```text
crates/core/src/models/<name>/
├── mod.rs     -- facade: pub use model::*; pub(crate) use repo::*; + cfg(test) mod tests
├── model.rs   -- public data types (Collection, NewCollection, …) with #[derive(sqlx::FromRow)]
├── repo.rs    -- crate-internal repository functions (insert, find_by_id, …)
└── tests.rs   -- unit tests for this model's repository
```

```mermaid
graph LR
    subgraph "crates/core/src/models/ -- 24 entity modules"
        L[library/<br/>model.rs + repo.rs]
        MI[media_item/<br/>model.rs + repo.rs]
        MM[media_metadata/<br/>model.rs + repo.rs]
        MO[metadata_override/<br/>model.rs + repo.rs]
        G[genre/<br/>model.rs + repo.rs]
        P[person/<br/>model.rs + repo.rs]
        C[collection/<br/>model.rs + repo.rs]
        F[user_favorite/<br/>model.rs + repo.rs]
        TS[tv_show/<br/>model.rs + repo.rs]
        TSN[tv_season/<br/>model.rs + repo.rs]
        U[user/<br/>model.rs + repo.rs]
        AR[artist/<br/>model.rs + repo.rs]
        AL[album/<br/>model.rs + repo.rs]
        TI[technical_info/<br/>model.rs + repo.rs]
        SP[smart_playlist/<br/>model.rs + repo.rs]
        SUB[subtitle/<br/>model.rs + repo.rs]
        SES[session/<br/>model.rs + repo.rs]
        UL[user_library/<br/>model.rs + repo.rs]
        ST[share_token/<br/>model.rs + repo.rs]
        PB[playback_state/<br/>model.rs + repo.rs]
        TP[trickplay/<br/>model.rs + repo.rs]
        DL[download/<br/>model.rs + repo.rs]
        AF[activity_feed/<br/>model.rs + repo.rs]
        WC[webhook_config/<br/>model.rs + repo.rs]
    end

    SCANNER[Scanner] --> MI
    SCANNER --> MM
    SERVICES[Application Services<br/>core/services] --> L
    SERVICES --> MI
    SERVICES --> MO
    SERVICES --> G
    SERVICES --> P
    HANDLERS[API Handlers] --> SERVICES

    style L fill:#1565c0,color:#fff
    style MI fill:#1565c0,color:#fff
    style MM fill:#1565c0,color:#fff
    style MO fill:#1565c0,color:#fff
    style G fill:#1565c0,color:#fff
    style P fill:#1565c0,color:#fff
    style C fill:#1565c0,color:#fff
    style TI fill:#1565c0,color:#fff
    style SP fill:#1565c0,color:#fff
    style SUB fill:#1565c0,color:#fff
    style SES fill:#1565c0,color:#fff
    style UL fill:#1565c0,color:#fff
    style ST fill:#1565c0,color:#fff
    style PB fill:#1565c0,color:#fff
    style TP fill:#1565c0,color:#fff
    style DL fill:#1565c0,color:#fff
    style AF fill:#1565c0,color:#fff
    style WC fill:#1565c0,color:#fff
```

**Visibility rules (ADR-023):**
- `model.rs` types are `pub` -- visible to all crates.
- `repo.rs` functions are `pub(crate)` in production builds -- the API crate cannot import
  them directly; handlers must go through services (ADR-022).
- Under the `test-utils` feature (enabled by mariner/mariner-bench dev-dependencies),
  repos are re-exported as `pub` so integration tests can seed data (ADR-018).

No raw `sqlx::query!` call lives outside `crates/core/src/models/`. Callers never
write SQL themselves and never reach into another table's module.

**MAR-024 additions:** New repository functions for the enrichment pipeline:
- `tv_show::find_by_title_and_library(pool, title, library_id)` -- upsert-or-insert pattern
- `tv_season::find_by_show_id_and_season_number(pool, show_id, season_number)` -- dedup check
- `album::find_by_artist_id_and_title(pool, artist_id, title)` -- upsert-or-insert
- `genre::find_by_name_case_insensitive(pool, name)` -- `LOWER(name) = LOWER(?)`
- `artist::find_by_name_case_insensitive(pool, name)` -- `LOWER(name) = LOWER(?)`
- `person::find_by_name_case_insensitive(pool, name)` -- `LOWER(name) = LOWER(?)`
- `media_metadata::model` -- `UpsertMetadata` gained `needs_review: bool`
- `media_metadata::repo` -- all queries include `needs_review` column

**MAR-048 additions:** two new repository modules:
- `activity_feed/` -- `insert`, `find_recent` (paginated, newest first via
  `created_at DESC, id DESC`), `count`, `delete_older_than` (retention window),
  `delete_beyond_newest` (row cap)
- `webhook_config/` -- `insert`, `find_by_id`, `find_all`, `find_enabled_for_event`
  (enabled rows filtered in Rust), `delete_by_id`

---

## 11. Current Gaps (Explicitly Deferred)

| Gap | Deferred to | Why |
|-----|-------------|-----|
| Automatic scan-on-startup | Not yet assigned | Fresh instance has empty DB until scan triggered externally (bench binary, future trigger-scan endpoint -- blocked on the library↔path model, see `docs/api-endpoint-roadmap.md` §3) |
| FTS5 full-text search | MAR-015 | v1 uses `LIKE '%query%'` substring matching |
| Transcoding | MAR-028 (shipped) | Software transcoding (ffmpeg) with capability-decision layer -- direct play when compatible, transcode when not |
| HLS adaptive-bitrate | MAR-031 (shipped) | Fixed 1080p/720p/480p ladder, TTL-based segment cleanup, single-ffmpeg multi-rendition transcode |
| Subtitle extraction | MAR-030 (shipped) / MAR-031 | Discovery + on-demand extraction + WebVTT conversion shipped (MAR-030); HLS subtitles and track-selection UI deferred |
| Idle RAM measurement | MAR-048 | Scanner throughput measured; RSS deferred |
| Remote access | MAR-035 (shipped) | TLS, trusted proxies, forwarded headers, reverse proxy docs shipped |

Shipped 2026-08-02 (see `docs/api-endpoint-roadmap.md`): collections CRUD
(MAR-016), favorites/watchlist (MAR-022), playback-state / continue-watching /
next-up endpoints (MAR-025), TV show/season browse (MAR-017), artist/album
browse (MAR-018), technical-info reads (MAR-021), metadata override endpoints
(MAR-012), single-item enrichment trigger (MAR-024).

---

## 12. Remote Access (MAR-035)

Mariner supports two deployment modes for remote access:

```mermaid
flowchart TD
    TUNNEL["Cloudflare Tunnel<br/>(no port forwarding)"]
    PROXY["Reverse proxy<br/>(nginx / Caddy)"]
    DIRECT["Direct TLS<br/>(Mariner serves HTTPS)"]

    INTERNET["Client (internet)"]

    INTERNET -->|TLS at Cloudflare edge| TUNNEL
    INTERNET -->|TLS at proxy| PROXY
    INTERNET -->|TLS at server| DIRECT

    TUNNEL -->|"cloudflared → HTTP"| MARINER["Mariner<br/>0.0.0.0:7797"]
    PROXY -->|"reverse proxy → HTTP"| MARINER
    DIRECT -->|"HTTPS"| MTS["Mariner + TLS<br/>0.0.0.0:7797"]

    style TUNNEL fill:#f57c00,color:#000
    style PROXY fill:#1976d2,color:#fff
    style DIRECT fill:#388e3c,color:#fff
    style MARINER fill:#4a90d9,color:#fff
```

### Configuration

New `[server]` fields (all optional -- omitting them keeps the simple
plain-HTTP loopback default):

| Field | Type | Default | Description |
|---|---|---|---|
| `tls_cert_path` | `PathBuf?` | `None` | PEM-encoded TLS certificate |
| `tls_key_path` | `PathBuf?` | `None` | PEM-encoded TLS private key |
| `trusted_proxies` | `[IpAddr]` | `[]` | Proxy IPs whose `X-Forwarded-*` headers are trusted |
| `public_url` | `String?` | `None` | Externally-visible base URL for absolute URL construction |

Env vars: `MARINER_SERVER__TLS_CERT_PATH`, `MARINER_SERVER__TLS_KEY_PATH`,
`MARINER_SERVER__TRUSTED_PROXIES` (comma-separated),
`MARINER_SERVER__PUBLIC_URL`.

### Forwarded headers middleware

A Tower layer (`ForwardedHeadersLayer`) resolves `X-Forwarded-For`,
`X-Forwarded-Proto`, and `X-Forwarded-Host` -- but **only** when the peer
IP matches an entry in `trusted_proxies`. Headers from arbitrary IPs are
silently ignored (secure-by-default). Resolved values are stored in request
extensions (`ClientIp`, `ClientScheme`, `ClientHost`).

### Middleware stack (updated)

```
Request → CORS → RequestId propagation → Trace → RequestId generation
           → ForwardedHeaders → Handler
```

The `ForwardedHeadersLayer` is the innermost layer (runs first on the
request path) so trace logging sees the resolved client IP, not the
proxy's.

### TLS binding

When both `tls_cert_path` and `tls_key_path` are set, the `mariner`
binary binds with `axum_server::bind_rustls` (rustls).  When unset,
plain HTTP via `axum::serve` is used.  Setting only one of the pair
is a config error caught at startup.

### Reverse proxy documentation

Shipped in `docs/remote-access/`:
- `nginx.example` -- full nginx reverse proxy config with TLS termination
- `Caddyfile.example` -- Caddy with automatic Let's Encrypt
- `traefik.example` -- Traefik with Docker labels + Let's Encrypt (ideal for Dokploy)
- `cloudflare-tunnel.md` -- step-by-step Cloudflare Tunnel setup (for
  users behind CGNAT)

The main guide (`docs/remote-access.md`) includes a decision tree so
users can find the right path for their network situation.

### Docker deployment (MAR-039)

Mariner ships as a single Docker image (`Dockerfile` + `docker-compose.yml`
at the repo root) -- full guide in `docs/docker.md`. The compose example
uses the **Docker bridge gateway `172.17.0.1`** as the `trusted_proxies`
value, matching the guidance in the remote-access docs above. The image
bundles ffmpeg/ffprobe and documents the NVIDIA Container Toolkit
requirement for hardware transcoding (NVENC passthrough) rather than
silently failing on it.

---

## 13. Parental Controls (MAR-034)

Per-user content restriction built on MAR-023's free-text `content_rating`
column and MAR-033's per-user accounts.

### Rating ordering

`content_rating` is free text, so enforcement needs an ordering. The curated
severity table lives in `crates/core/src/parental.rs` -- the **single source of
truth** for rating levels (SQL filters are built from its allow-list, never
from a second copy of the table):

| Level | MPAA (movies) | US TV guidelines |
|---|---|---|
| 1 | G | TV-Y, TV-Y7, TV-G |
| 2 | PG | TV-PG |
| 3 | PG-13 | TV-14 |
| 4 | R | TV-MA |
| 5 | NC-17 | -- |

Ratings outside the table (regional systems, provider variants) are treated
as **exceeding any configured maximum** (conservative: hide content whose
rating we cannot interpret). Items with **no rating data** (`NULL`) pass --
enforcement requires data, and blocking every un-enriched item would empty
restricted accounts. Both policies are documented v1 decisions.

### Enforcement -- at the query layer, not the UI

A restricted item never appears in any API response the restricted account is
entitled to. Two enforcement shapes, sharing one predicate builder
(`media_metadata::push_content_rating_filter`, ADR-014 -- it filters on that
table's column):

**Listings -- SQL pushdown** (`(mm.content_rating IS NULL OR
UPPER(mm.content_rating) IN (…))` in the query):

| Surface | Repo functions |
|---|---|
| Browse -- library items | `media_item::find_by_library_id_paginated` / `count_by_library_id` |
| Browse -- genre items | `media_item::find_by_genre_id_paginated` / `genre::count_items_by_genre` |
| Browse -- person credits | `media_item::find_by_person_id_paginated` / `person::count_items_by_person` |
| Search (MAR-015) | `media_item::search_by_title` / `count_search_by_title` |
| Smart playlists (MAR-026) | `smart_playlist::find_matching_items` / `count_matching_items` |
| Collections (MAR-016) | `collection::find_items_by_collection_id_paginated` / `count_items_by_collection_id` |
| Favorites (MAR-022) | `favorite::list_for_user_paginated` / `count_by_user_id` |
| Continue-watching (MAR-025) | `playback_state::find_continue_watching` |
| Shows / seasons (MAR-017) | `media_item::find_by_show_id_paginated` / `count_by_show_id` / season twins |
| Artists / albums (MAR-018) | `media_item::find_by_artist_id_paginated` / `count_by_artist_id` / album twins |

**Single-item surfaces -- shared check** (`services/parental.rs`
`assert_item_viewable` → `ContentRestriction::allows(rating)`, 404 semantics):
item detail, direct-play streaming, HLS session start, subtitles (list +
serve), technical-info, playback-state (GET/PUT), next-up (restricted next
episode is suppressed as if the show ended), the enrichment trigger, the
metadata-override read/apply/clear endpoints, and the favorite/collection
**add** membership endpoints (closes the sequential-ID enumeration vector -- a
404, not a confirming success). Both shapes apply identical allow-list
semantics -- NULL passes, known ≤ max passes, unknown/above-max blocked
(conservative).

The handler resolves the effective restriction per request via
`ContentRestriction::for_session(user, pin_override_active)`: admins are never
restricted, and an active session override lifts the restriction. Detail-page
counts (library/genre/show) reflect the filtered totals; aggregate LIST-page
counts (`/libraries`, `/genres`, `/people`, all-shows, all-artists) are
deliberately unfiltered -- aggregate metadata, not content.

### PIN-gated session override

`POST /api/v1/auth/pin-override` verifies a short numeric PIN (4–8 digits,
Argon2id-hashed in `users.pin_hash`, separate from the account password) and
sets `sessions.pin_override_expires_at = sessions.expires_at` -- the override
lasts for the **remainder of the current session only** and never changes the
stored max rating. The middleware's session validation carries the derived
`pin_override_active` flag into every handler, so enforcement needs no extra
query per request. Wrong PIN → 401; no restriction/PIN configured → 422.

**Brute-force protection:** after 5 consecutive wrong attempts the PIN is
locked per-account (not per-session, so re-login cannot reset it) for 5
minutes (`users.pin_locked_until`) → 429 `too_many_requests` with the
retry window; a successful entry resets the counter and an expired lock is
cleared on the next attempt.

### Admin surface

`PUT /api/v1/users/{id}` (admin-only) sets `display_name`, `is_admin`,
`max_content_rating` (validated against the rating table, unknown → 422), and
`pin` (hashed; null clears). `UserResponse` exposes `max_content_rating`;
password and PIN hashes are never exposed.

---

## 14. Guest Sharing (MAR-036)

A lighter-weight sharing mechanism than MAR-033 accounts: an admin issues a
signed, time-limited token scoped to **exactly one library or one media item**,
and a guest consumes it through unauthenticated endpoints that serve nothing
outside the token's scope.

### Token model -- scope, expiry, revocation

- **Scope is exactly one library or one item per token** (schema `CHECK` in
  `share_tokens`). An admin wanting to share several things issues several
  tokens. A library token grants read/stream access to every item in that
  library; an item token grants access to exactly that item -- it can never be
  used to browse the containing library (403 `ShareTokenScopeMismatch`).
- **Revocation is independent of expiry.** `expires_at` (NULL = never) sets the
  natural lifetime; `revoked_at` kills the token immediately -- the "oops,
  shared the wrong thing" case -- even when `expires_at` is still in the
  future. `DELETE /share-tokens/{token}` is idempotent for already-revoked
  tokens.
- **No guest accounts.** Tokens carry no user identity; per-user tables
  (`playback_state`, `smart_playlists`, favorites, …) never apply to guest
  access. Guest streams create **no playback session and publish no
  `StreamStarted` event** (the authenticated stream route owns those).
- **Stateless validation.** Every guest request validates the token fresh:
  unknown / expired / revoked → 401 `unauthorized` with a distinct message
  (the guest UI can tell "link expired" from "link revoked"); a valid token
  used outside its scope → 403 `forbidden`. `find_by_token` deliberately
  returns rows regardless of expiry/revocation -- `ShareService::validate`
  applies the checks so the two rejection reasons stay distinguishable.

### Token lifecycle

```mermaid
sequenceDiagram
    participant Admin as Admin (session)
    participant API as API
    participant DB as SQLite
    participant Guest as Guest (no session)

    Admin->>API: POST /api/v1/share-tokens {scope_type, scope_id, expires_in_seconds?}
    API->>DB: INSERT share_tokens (UUID token, scope, created_by, expires_at)
    API-->>Admin: ShareTokenResponse {token, scope, expires_at}
    Note over Admin: shares link: {base}/api/v1/share/{token}

    Guest->>API: GET /api/v1/share/{token}
    API->>DB: SELECT share_tokens WHERE token = ?
    API-->>Guest: 200 {scope_type, library|item, expires_at}

    Guest->>API: GET /api/v1/share/{token}/items/{id}/stream
    API->>API: validate (revoked_at NULL && not expired) + scope-check item
    API-->>Guest: 200 media bytes (direct play / transcode)

    Admin->>API: DELETE /api/v1/share-tokens/{token}
    API->>DB: UPDATE share_tokens SET revoked_at = now
    API-->>Admin: 200 revoked
    Note over Guest,API: next guest request → 401 (revoked, even if not expired)
```

### Guest scope resolution

`ShareService::validate_scope_for_item(token, item_id)` enforces the only
rule that matters: a library token covers items whose `library_id` matches
(resolved via the single-column `media_item::find_library_id`); an item token
covers exactly its own `item_id` -- compared by id, no item fetch. Item detail
and stream endpoints call the no-fetch variant before serving, then fetch the
row themselves (`browse_service.get_item` / `StreamService::resolve_metadata`)
-- the round-2 review finding that the original `resolve_item` fetched the bare
row twice per request; `resolve_item` now composes `validate_scope_for_item`
plus the fetch for callers that genuinely need the row. The guest library
listing rejects item tokens upfront (`ShareTokenScopeMismatch`). Guests carry
no per-user content restriction -- the token's scope *is* the access control
(an admin explicitly chose what to share).

Consequence of the `ON DELETE RESTRICT` scope FKs: an item or library that a
share token references cannot be hard-deleted while the token lives. The
realistic "gone" state for a shared item is the scanner's soft-delete
(`missing_since`), which the guest stream path rejects via
`resolve_metadata`'s file-missing check and the guest detail path serves as
usual -- scope checks deliberately do not encode existence.

### Admin surface

`GET/POST /api/v1/share-tokens` and `DELETE /api/v1/share-tokens/{token}`
are admin-only (MAR-033's admin role gates issuance). `expires_in_seconds`
must be ≥ 60 when present (422 otherwise); the library/item must exist (404).
`list_by_creator` returns the admin's own tokens newest-first, including
revoked and expired ones -- the oversight view of outstanding share links.

### Known v1 limits

- No guest HLS sessions and no guest subtitle endpoints yet -- guests get item
  detail + direct-play/transcode streams only (MAR-036 out of scope).
- Share tokens travel in the URL path by design (share links); request logs
  therefore record them -- same property as any token-in-URL access model.
- A guest landing page UI is deferred (MAR-061).
