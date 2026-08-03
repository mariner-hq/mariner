# Mariner — API Endpoint Roadmap

Status legend:

- ✅ **shipped** — endpoint exists and is wired into the router
- 🚧 **buildable now** — the underlying schema/repository/service exists; the endpoint has no dependency on future work and can be implemented today
- 🔮 **deferred** — depends on future work; the dependency is named in the "Depends on" note

Convention note: every model/repo below is already in the database with a
complete repository (ADR-014) and, where the feature is user-scoped, is
currently attached to the single default `owner` account (MAR-025's
`ensure_default_owner`). When MAR-033/034 land, user-scoped endpoints switch
from the implicit owner to the authenticated user — no schema change needed.

Status log:

- **2026-08-02** — all of §2 shipped (33 endpoints). Sub-router convention
  adopted (see §6).
- **2026-08-03** — guest sharing shipped (MAR-036, §2.11): admin share-token
  management + token-scoped guest browse/stream.

---

## 1. Shipped endpoints — original surface (pre-2026-08-02)

All routes mount under `/api/v1`. The 18 routes below were the entire API
surface before the exposure pass; §2 documents the 33 endpoints added since.
The full current surface is always visible in `/api/v1/openapi.json`.

| Method | Path | Resource | Task |
|---|---|---|---|
| GET | `/health` | system | MAR-013 |
| GET | `/openapi.json` | system | MAR-013 |
| GET | `/docs` | system (Scalar UI) | MAR-013 |
| GET | `/libraries` | libraries | MAR-014 |
| GET | `/libraries/{id}` | libraries | MAR-014 |
| GET | `/libraries/{id}/items` | libraries | MAR-014 |
| GET | `/genres` | genres | MAR-019 |
| GET | `/genres/{id}` | genres | MAR-019 |
| GET | `/genres/{id}/items` | genres | MAR-019 |
| GET | `/people` | people | MAR-020 |
| GET | `/people/{id}` | people | MAR-020 |
| GET | `/people/{id}/credits` | people | MAR-020 |
| GET | `/items/{id}` | items | MAR-014 |
| GET | `/search` | search | MAR-015 |
| POST | `/smart-playlists` | smart-playlists | MAR-026 |
| GET | `/smart-playlists` | smart-playlists | MAR-026 |
| GET | `/smart-playlists/{id}` | smart-playlists | MAR-026 |
| PUT | `/smart-playlists/{id}` | smart-playlists | MAR-026 |
| DELETE | `/smart-playlists/{id}` | smart-playlists | MAR-026 |
| GET | `/smart-playlists/{id}/items` | smart-playlists | MAR-026 |

---

## 2. Past-feature gaps — ✅ shipped 2026-08-02

All of §2 was previously built as schema + repository (+ service) without an
API surface; every endpoint below is now implemented, wired into the router,
and covered by route tests. DTOs follow ADR-017/019; request validation stays
in the services (ADR-022).

### 2.1 Metadata overrides (MAR-012)

| Method | Path | Notes |
|---|---|---|
| GET | `/items/{id}/metadata` | provider row + override rows (`MetadataDetailResponse`) |
| PUT | `/items/{id}/metadata` | body `{field_name, value}`; validation per `OVERRIDE_FIELDS` (422) |
| DELETE | `/items/{id}/metadata` | body `{field_name}`; clears one override field |

### 2.2 Collections (MAR-016)

| Method | Path | Notes |
|---|---|---|
| GET | `/collections` | owner's collections with item counts |
| POST | `/collections` | create `{name}` → 201 |
| GET | `/collections/{id}` | detail with item count |
| PUT | `/collections/{id}` | rename |
| DELETE | `/collections/{id}` | → 204 |
| GET | `/collections/{id}/items` | paginated, fully enriched items |
| POST | `/collections/{id}/items` | add `{media_item_id, position?}`; duplicate adds are a no-op |
| DELETE | `/collections/{id}/items/{itemId}` | → 204 |
| PUT | `/collections/{id}/items/order` | reorder `{order: [{media_item_id, position}]}` |

### 2.3 Favorites / watchlist (MAR-022)

| Method | Path | Notes |
|---|---|---|
| GET | `/favorites` | paginated, fully enriched items, newest first |
| PUT | `/favorites/{itemId}` | add (idempotent) |
| DELETE | `/favorites/{itemId}` | remove (idempotent) → 204 |
| — | `ItemResponse.favorited: bool` | new field on the shared item DTO, batch-populated across every listing |

### 2.4 TV shows / seasons (MAR-017)

| Method | Path | Notes |
|---|---|---|
| GET | `/shows` | all shows (optional `library_id` filter) with episode counts |
| GET | `/shows/{id}` | detail with seasons + episode count |
| GET | `/shows/{id}/seasons` | seasons for show |
| GET | `/shows/{id}/items` | all episodes, paginated + enriched |
| GET | `/seasons/{id}` | season detail with parent show |
| GET | `/seasons/{id}/items` | episodes in season, paginated + enriched |

### 2.5 Artists / albums (MAR-018)

| Method | Path | Notes |
|---|---|---|
| GET | `/artists` | all artists with album counts |
| GET | `/artists/{id}` | detail with albums |
| GET | `/artists/{id}/albums` | albums by artist |
| GET | `/artists/{id}/items` | all tracks by artist (via albums), paginated + enriched |
| GET | `/albums/{id}` | album detail with artist |
| GET | `/albums/{id}/items` | tracks in album, paginated + enriched |

### 2.6 Technical info (MAR-021)

`GET /items/{id}/technical-info` returns the probed summary (`null` when not
probed yet) plus audio and subtitle track lists.

### 2.7 Playback state (MAR-025)

| Method | Path | Notes |
|---|---|---|
| PUT | `/items/{id}/playback-state` | body `{position_seconds, duration_seconds}`; 204 below the 5% floor, `completed` flips at ≥95% |
| GET | `/items/{id}/playback-state` | resume position; 404 when no state exists |
| GET | `/continue-watching` | in-progress items above the ignore floor, enriched |
| GET | `/items/{id}/next-up` | next episode; 204 at end of show / for movies |

### 2.8 Single-item enrichment (MAR-024)

`POST /items/{id}/enrich` runs the existing `EnrichmentService` synchronously
(204); 503 when no providers are configured. The bulk library-wide variant
remains deferred (§3).

### 2.9 Direct-play streaming (MAR-027)

| Method | Path | Notes |
|---|---|---|
| GET | `/items/{id}/stream` | serve raw file with Range support (200/206/416); HEAD supported |

---

## 2.10 Subtitles (MAR-030) — ✅ shipped 2026-08-02

`GET /items/{id}/subtitles` lists every discoverable track — embedded
streams (ffprobe) + sidecar files. `GET /items/{id}/subtitles/{track_id}`
serves the track as WebVTT for HTML5 `<track>`; embedded tracks are
extracted and SRT/ASS converted on first request, then cached
(`subtitles.cache_dir`). See `.agents/context.md` for the on-demand design.

---

## 2.11 Guest sharing (MAR-036) — ✅ shipped 2026-08-03

Admin issues signed, time-limited share tokens scoped to **exactly one
library or one item**; guests consume them through unauthenticated routes that
validate the token on every request and serve nothing outside its scope.

| Method | Path | Notes |
|---|---|---|
| GET | `/share-tokens` | admin: list own tokens (incl. revoked/expired, newest first) |
| POST | `/share-tokens` | admin: issue token `{scope_type: library\|item, scope_id, expires_in_seconds?}` (≥60 s or null = never) |
| DELETE | `/share-tokens/{token}` | admin: revoke immediately — independent of natural expiry |
| GET | `/share/{token}` | guest: resolve scope (library w/ count or item) — 401 unknown/expired/revoked |
| GET | `/share/{token}/items` | guest: paginated library items — **item tokens get 403** (cannot browse the containing library) |
| GET | `/share/{token}/items/{id}` | guest: item detail — 403 outside scope |
| GET/HEAD | `/share/{token}/items/{id}/stream` | guest: direct play + optional transcode profile — no playback session (MAR-036) |

Guests never get an account, no playback state, and no per-user features.
Remaining: a guest landing page UI (MAR-061) and HLS/subtitles for guests
(deferred).

---

| Endpoint(s) | Task | Depends on |
|---|---|---|
| `POST /libraries/{id}/scan` (+ scan status) | MAR-004/005 | **Library↔path mapping.** The `libraries` table has no `path` column and nothing in production populates it — `library::insert` is only used by tests/bench. A scan endpoint needs to know where a library lives on disk. Lands with library CRUD / setup (MAR-056) and migrate (MAR-097). Also needs `ScannerService` wired into `AppState`. |
| `POST /libraries` / `PUT /libraries/{id}` / `DELETE /libraries/{id}` | MAR-003/014 | Library CRUD + config↔DB sync + a `path` column (schema change). Currently libraries exist only as `Vec<PathBuf>` in config. MAR-056 (setup wizard), MAR-097 (migrate). |
| `POST /libraries/{id}/enrich` (bulk) | MAR-024 | Long-running operation with cancellation + `BulkEnrichmentProgress` events; needs an async job/progress channel (SSE, MAR-086). The single-item variant is **shipped** (§2.8). |
| `GET /items/{id}/nfo` (export) | MAR-010 | NFO module only writes to disk (`export` takes a path) and is movie-only; needs a serialize-to-string refactor plus a clean effective-metadata → provider-metadata conversion. Low priority. |
| Auth (sessions, login/logout), users CRUD + profile updates, library grants, parental controls (max rating + PIN override), devices | MAR-033/034/058/098 | Sessions, users CRUD, library grants, and parental controls are **shipped** (MAR-032/033/034). Remaining: device/session management endpoints (MAR-058/098). |
| Streaming: HLS, trickplay, chapters | MAR-031/032/047/048 | Subtitle discovery/extraction/WebVTT serving is **shipped** (MAR-030, §2.10); HLS (MAR-031), trickplay thumbnails (MAR-047), chapters (MAR-048) build on the direct-play (MAR-027) + transcode (MAR-028/029) baseline. |
| `needs_review` surfacing + filter, re-match, match-confirm | MAR-053/069 | MAR-053 UI task; `needs_review` column exists (MAR-024). |
| `POST /items/bulk` | MAR-090 | MAR-090 backlog task (batch repo functions already exist). |
| `GET /items` flat listing, `/items/random`, `/home` rows, calendar, what's-new | MAR-064/067/070/072/093 | Home-surface backlog tasks; the batch enrichment path they need exists. |
| Webhooks, activity feed, presence, party sessions, SSE `/events` | MAR-051/052/076/086 | Push infrastructure: a single SSE bridge over the existing `EventBus` — currently only `LoggingSubscriber` is registered. |
| Shares / guest tokens, public pages | MAR-061/087/092 | **Guest-token backend is shipped (MAR-036, §2.11)**. Remaining: a zero-setup guest share landing page UI (MAR-061) and public library pages (MAR-091). |
| Watch-time stats, screen-time, bandwidth caps, settings | MAR-085/091/096/099 | MAR-034 users; per-user settings surface. |
| Sync (cross-server), import (Plex/Jellyfin), backups, migrate, health-check, schedule | MAR-050/075/079/089/094/097 | Distinct backlog features; several need new tables/columns. |
| Live TV / DVR | MAR-055 | Explicitly v2; tuner + EPG model is entirely new. |

---

## 4. Backlog features → endpoint implications (MAR-027 → MAR-100)

The full per-feature analysis lives in the MAR-027→100 task list and the
2026-08-01 API-exposure evaluation. Condensed map by cluster:

- **Streaming core** (MAR-027/028/029): `GET /items/{id}/stream` (Range,
  capability-profile param at MAR-028), `GET /system/transcode-capabilities`
  (MAR-029), `GET /items/{id}/playback-info` (MAR-054).
- **Subtitles** (MAR-030 **shipped** — §2.10; MAR-031): `GET /items/{id}/subtitles`, `GET /items/{id}/subtitles/{track_id}` (WebVTT).
- **HLS / trickplay / chapters** (MAR-032/047/048): `/items/{id}/hls/*`,
  `/items/{id}/trickplay/*`, `/items/{id}/chapters`.
- **Auth / users / parental / devices** (MAR-033/034/035/058/098):
  `/auth/*`, `/users*`, `/devices*` — see §3.
- **Guest sharing** (MAR-036 **shipped** — §2.11): `/share-tokens*` (admin), `/share/{token}*` (guest browse/stream). Landing-page UI is MAR-061.
- **Provider gateway** (MAR-038): `GET /system/metadata-providers`.
- **Home surfaces** (MAR-064/067/070/093): `GET /home`, `/items/random`,
  `/home/on-this-day`, user home-row config.
- **Push / social** (MAR-051/052/076/086): SSE `GET /events`, `/webhooks*`,
  `/activity`, `/watch-sessions*`.
- **Admin / library ops** (MAR-056/066/075/080/089/094/097/100):
  `/system/setup-status`, `/system/storage`, `/system/backup|restore`,
  `/libraries/{id}/schedule|health-check|migrate`.
- **Bulk / stats / misc** (MAR-090/091/077/078/079/082/050): `/items/bulk`,
  `/users/{id}/stats`, `/items/{id}/recap`, `/items/duplicates|merge`,
  `/import/*`, `/requests*`, `/sync/*`.
- **No new API surface**: MAR-039 (UI), MAR-041 (client-driven + handoff),
  MAR-042/043 (packaging), MAR-044/045 (static), MAR-046 (tooling),
  MAR-057 (error copy), MAR-061/074 (client modes), MAR-071 (i18n),
  MAR-084 (mDNS), MAR-088 (served doc).

---

## 5. Cross-cutting infrastructure notes

1. **No file/stream serving layer** — MAR-027 is the keystone; everything
   file-related (§3 streaming row) waits on it.
2. **No flat `GET /items` listing** — every home-screen feature lacks a query
   surface today.
3. **No push channel** — `EventBus` exists; only `LoggingSubscriber` is
   registered. One SSE `GET /events` bridge serves MAR-051/052/076/086.
4. **`AppState` service gaps to close when endpoints land:** no
   `ScannerService`, `ProbeService`, `PlaybackService`, `CollectionService`,
   `FavoriteService`, or override/technical-info service; `EnrichmentService`
   has no `FromRef`.
5. **Library-path gap** — the `libraries` table has no path column and
   production never populates it; blocks scan triggers and library CRUD (§3).
6. **Auth is the gate** — MAR-033/034 precede most user-scoped work; the
   single-owner pattern keeps everything shippable until then.

---

## 6. Conventions — sub-router per resource (adopted 2026-08-02)

Every route module in `crates/api/src/routes/` exposes its own
`pub fn router() -> Router<crate::AppState>` registering its **full**
`/api/v1/...` paths — identical to the `#[utoipa::path]` annotations, so the
served route and the documented route can never drift. `routes/mod.rs` only
composes them via `Router::merge` (a conflict panics, catching duplicate
paths at startup). `create_router` merges (not nests) the versioned router.

Supporting rules:

- Shared pagination (`PaginationParams`, `clamp_pagination`, and the
  `DEFAULT_PAGE_LIMIT`/`MAX_PAGE_LIMIT` consts) lives in `routes/pagination.rs`;
  resource modules import from there, never from another resource.
- Handlers stay in the resource file; response DTOs stay in `dto.rs`
  (ADR-017); request bodies stay next to their handlers.
- New resources follow the same test pattern: a local `test_router` built
  from the module's own `router()`, seed helpers, status-code + key-field
  assertions.
