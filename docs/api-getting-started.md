# Mariner API -- Getting Started for Third-Party Clients

Mariner exposes a versioned REST API at `/api/v1` that lets you build
your own client -- a mobile app, a TV app, a custom frontend, or an
automation script. This guide walks through authentication, browsing,
and streaming so you can go from zero to a working client without
reading the full OpenAPI spec line by line.

## Quick reference

| What | Where |
|---|---|
| Interactive API browser | `GET /api/v1/docs` (Scalar UI -- try it in your browser!) |
| Raw OpenAPI 3.1 spec | `GET /api/v1/openapi.json` |
| Server health | `GET /api/v1/health` → `{"status": "ok"}` |

## 1. Authentication

Mariner uses **session-based auth** with `HttpOnly` cookies. Most content
endpoints require authentication; the exceptions are health, the OpenAPI
spec, the Scalar UI, and guest-share routes.

### First-run registration

When no users exist yet (fresh install), register the initial admin:

```http
POST /api/v1/auth/register
Content-Type: application/json

{
  "username": "admin",
  "password": "your-secure-password",
  "display_name": "Admin"     // optional
}
```

→ `201 Created` with an `AuthResponse` body (user object + session token)
and a `Set-Cookie: mariner_session=...` header.

This endpoint only works when zero users exist. After the first admin is
created, `POST /api/v1/auth/register` returns `403`.

A well-formed payload that fails validation returns `422`
(`unprocessable_entity`) — e.g. a password shorter than 8 characters.

### Login

```http
POST /api/v1/auth/login
Content-Type: application/json

{
  "username": "admin",
  "password": "your-secure-password"
}
```

→ `200 OK` with `AuthResponse` + session cookie.

### Session handling

The session cookie (`mariner_session`) is:

- **HttpOnly** -- not accessible from JavaScript
- **Secure** -- only sent over HTTPS
- **SameSite=Lax** -- sent on same-site requests
- **Path=/** -- sent to all endpoints
- Expires after the server-configured duration (default: 7 days of
  inactivity)

**Send the cookie on every subsequent request** and Mariner will
authenticate you automatically. For non-browser clients, you can extract
the `token` field from the `AuthResponse` and send it as the cookie
header:

```http
Cookie: mariner_session=<token>
```

Login, registration, and the OIDC callback also set a second, long-lived
cookie, `mariner_device` (same flags). It is **not** a credential — it only
groups the caller's sessions under one device for the device list
(`GET /api/v1/me/devices`). Persist it like the session cookie so repeated
logins from the same client map to one device; native clients may send it as
the `X-Mariner-Device` header instead.

### Logout

```http
POST /api/v1/auth/logout
Cookie: mariner_session=<token>
```

→ `200 OK`. Destroys the session. The cookie is invalidated immediately.

### 401 vs 403

- **401 Unauthorized** -- no valid session (login needed, or session
  expired).
- **403 Forbidden** -- you're authenticated but don't have permission
  (e.g., a standard user trying to list all users, or a guest token
  trying to browse outside its scope).

### OIDC (optional)

If the admin configured an OpenID Connect provider, clients can use
`GET /api/v1/auth/oidc/login` (redirects to the provider) and
`GET /api/v1/auth/oidc/callback` (handles the authorization code).
This is a browser-based flow -- non-browser clients should use
username/password login.

### Who am I, and self-service

`GET /api/v1/auth/me` returns the signed-in `UserResponse`, which now
**embeds a `profile` object** (persona `kind`, avatar, content ceiling)
alongside the account fields. A client that already calls it needs no second
request for the profile.

The caller's own data lives under the `me` tag, all scoped to the session
(no id in the path):

| Endpoint | Purpose |
|---|---|
| `PUT /me/profile` | Set your display name and avatar |
| `PUT /me/password` | Change your password (revokes every other session) |
| `GET/PUT/DELETE /me/preferences[/{key}]` | Read, set, or reset a registry-validated viewer preference |
| `GET /me/stats` | Your own completed-watch totals |
| `GET/DELETE /me/sessions[/{id}]` | List or revoke your own sessions |

## 2. Pagination

Every item-listing endpoint uses the same pagination contract:

| Parameter | Type | Default | Range |
|---|---|---|---|
| `offset` | integer | `0` | ≥ 0 |
| `limit` | integer | `20` | 1–100 |

Responses include `total`, `offset`, and `limit` so you know how many
items are available and where you are:

```json
{
  "items": [...],
  "total": 142,
  "offset": 0,
  "limit": 20
}
```

This convention is applied uniformly everywhere: libraries, genres,
people, shows, music, favorites, collections, playlists, search, and
guest shares. The same `PaginationParams` struct is extracted in
`routes/pagination.rs` -- there's one implementation, not per-endpoint
duplication.

## 3. Walkthrough: list → browse → stream

Here's a worked example that takes you from a cold start to streaming a
file. All requests include the session cookie after login.

> **Ids are UUID v7 strings.** Every entity id in the API (`id`,
> `library_id`, `media_item_id`, …) is a UUID v7 string — never a
> sequential integer. Ids are minted by the server and are unguessable;
> treat them as opaque strings and never assume ordering or
> predictability.

### 3.1 List your libraries

On a fresh server the list is empty — a library must exist before items
can be scanned in. The first-run flow: detect candidate folders, create a
library per folder, then start a scan.

```http
GET /api/v1/libraries/detect-folders
Cookie: mariner_session=<token>
```

→ `200 OK` (admin only) — media folders found on the server filesystem
with a guessed type, total size, and matching-file count:

```json
[
  {
    "path": "/media/movies",
    "type": "movie",
    "size_bytes": 2400000000000,
    "item_count": 142
  }
]
```

Create a library for one of them (name is unique; the path must exist and
be a directory, otherwise `422 unprocessable_entity`):

```http
POST /api/v1/libraries
Content-Type: application/json
Cookie: mariner_session=<token>

{
  "name": "Movies",
  "type": "movie",
  "path": "/media/movies"
}
```

→ `201 Created` with the `LibraryResponse`. Duplicate names return `409
conflict`.

Start the scan pipeline (walk → probe → enrichment → trickplay) — it runs
in the background and returns immediately:

```http
POST /api/v1/libraries/a1b2c3d4-0000-7000-8000-000000000001/scan
Cookie: mariner_session=<token>
```

→ `202 Accepted` with `{ "library_id": "..." }`. Progress streams over
`GET /api/v1/events` (SSE) as `scan.started`, `scan.walk_progress`,
`probe.batch_progress`, `enrichment.progress`, `scan.completed` — the
`event:` field routes the message, and each payload embeds its own
`event` name plus the `library_id`. `POST /libraries/{id}/scan/cancel`
requests a cooperative stop. A second start while one is running returns
`409 conflict`.

Now the list is populated:

```http
GET /api/v1/libraries
Cookie: mariner_session=<token>
```

→ `200 OK`:

```json
[
  {
    "id": "a1b2c3d4-0000-7000-8000-000000000001",
    "name": "Movies",
    "type": "movie",
    "path": "/media/movies",
    "scan_status": "idle",
    "last_scan_at": 1722556800,
    "item_count": 42,
    "created_at": 1722556800,
    "updated_at": 1722556800
  }
]
```

`scan_status` is `"idle"` or `"scanning"` (persisted, so it survives SSE
reconnects); `last_scan_at` is null until the first completed scan.

### 3.2 Browse items in a library

```http
GET /api/v1/libraries/a1b2c3d4-0000-7000-8000-000000000001/items?offset=0&limit=5
Cookie: mariner_session=<token>
```

→ `200 OK` with a `PaginatedLibraryItemsResponse`: **structured, type-tagged
library entries**, never a flat pile of mixed media items. Each entry's
`kind` says what it is:

- `"movie"` / `"music"` — the playable file, wrapped in `item` (with merged
  metadata, genres, cast, crew, and a `favorited` boolean).
- `"tv"` — a whole show in `show`, with its `seasons` array; each season
  carries its `episodes` (`ItemResponse[]`). A TV library's episodes travel
  inside their show — they never spill into the listing.

The library endpoint is **type-aware by library type**: a TV library returns
`kind:"tv"` entries, a movie library `kind:"movie"`, a music library
`kind:"music"`. There is no separate episode-count field on a show — derive it
from `seasons[].episodes.length`.

The `sort` query parameter accepts `title` (default), `added`, and `year` —
`added` orders by insertion (`created_at` descending) and is the per-library
source for a "recently added" row (`?sort=added&limit=8`); no global
recently-added endpoint exists yet, so clients merge a few libraries
themselves.

### 3.2b Compound browsing: one query, every listing

Every listing surface — a library, a genre, a person's credits, a collection,
favorites, or the whole granted library set ("all") — is the same request:

```http
POST /api/v1/browse
Cookie: mariner_session=<token>
Content-Type: application/json

{
  "scope": { "kind": "library", "id": "<library-id>" },
  "sorts": ["rating_desc", "title_asc"],
  "filter": {
    "kind": "group",
    "conjunction": "and",
    "children": [
      { "kind": "clause", "field": "genre", "operator": "in",
        "value": { "type": "text_list", "value": ["<genre-id>"] } },
      { "kind": "clause", "field": "year", "operator": "gte",
        "value": { "type": "number", "value": 1990 } },
      { "kind": "clause", "field": "watched", "operator": "eq",
        "value": { "type": "bool", "value": false } }
    ]
  },
  "offset": 0,
  "limit": 24
}
```

`scope.kind` is one of `library`, `genre`, `person`, `collection`,
`favorites`, `all` (the id is required for everything but the last two).
`sorts` is an ordered list of `field_direction` tokens — `title`, `added`,
`updated`, `year`, `release_date`, `rating`, `popularity`, `runtime`, `size`,
`episode_count`, `season_count`, `next_air_date` — with `asc`/`desc`; unknown
tokens are rejected with `422`. A filter tree nests (`group` inside `group`)
and combines with `and`/`or`; each field accepts only the operators it means
(`year`/`rating`/`runtime` take comparisons, `genre`/`kind`/`person` take
membership, `title`/`company`/`network` take `contains`), and invalid pairs,
over-deep trees, or wrong-typed values are `422`s, never silent drops.

The response is the same `PaginatedLibraryItemsResponse` the library listing
returns, with `total` computed from the same predicate as the page — a card's
count can never disagree with the list it opens. `favorites` is the flat
exception: `POST /api/v1/browse/favorites` returns `PaginatedItemsResponse`
(file-level items, episodes included).

Gating is part of the query: a standard user only ever sees granted libraries
within their parental ceiling, and genre/person/favorites/collection listings
apply the same scope. A scope the viewer cannot see returns an empty page from
`POST /browse` (identical to a nonexistent id — no existence leak); the
convenience listing `GET /libraries/{id}/items` answers `404` instead.

```json
{
  "items": [
    {
      "kind": "movie",
      "item": {
        "id": "a1b2c3d4-0000-7000-8000-000000000010",
        "library_id": "a1b2c3d4-0000-7000-8000-000000000001",
        "path": "/media/movies/Inception.mkv",
        "title": "Inception",
        "year": 2010,
        "genres": [{"id": "a1b2c3d4-0000-7000-8000-000000000003", "name": "Science Fiction"}],
        "favorited": false,
        "...": "..."
      }
    },
    {
      "kind": "tv",
      "show": { "id": "a1b2c3d4-0000-7000-8000-000000000020", "title": "Example Series", "poster_url": "...", "...": "..." },
      "seasons": [
        { "season": { "id": "...", "season_number": 1, "...": "..." },
          "episodes": [ { "id": "...", "title": "S01E01", "...": "..." } ] }
      ]
    }
  ],
  "total": 42,
  "offset": 0,
  "limit": 5
}
```

Genre items, person credits, collections, and smart-playlist items return the
same `LibraryItemResponse` shape, so a client renders any browse surface by
switching on `kind`; so does `POST /api/v1/browse` (§3.2b), which is the one
transport behind them all. `favorites`, continue-watching, and the home
feed's `up_next` rail are file-level and still return flat `ItemResponse`
lists — up-next entries add `show_title` and `season_number` (null everywhere
else) so a card can label the episode with its show.

### 3.3 Get item detail

```http
GET /api/v1/items/a1b2c3d4-0000-7000-8000-000000000010
Cookie: mariner_session=<token>
```

→ Returns the full item with all metadata fields, cast, crew, and
genres.

### 3.4 Get the stream URL

```http
GET /api/v1/items/a1b2c3d4-0000-7000-8000-000000000010/stream
Cookie: mariner_session=<token>
```

→ `200 OK` with the media file bytes. Supports HTTP `Range` headers for
seeking. A `HEAD` request returns headers without the body (useful for
probing file size and content type).

For transcoding, add optional query parameters:

```http
GET /api/v1/items/a1b2c3d4-0000-7000-8000-000000000010/stream?container=mp4&video_codec=h264&audio_codec=aac
Cookie: mariner_session=<token>
```

When absent, Mariner direct-plays the source file. When the codecs are
browser-playable but the container isn't (e.g. h264/aac in an mkv), the same
URL serves a **Direct Stream** remux (`-c copy` into a fragmented MP4 — no
re-encode): a first play streams the growing file (chunked, no byte ranges;
HEAD on the URL reports `Accept-Ranges: none` until the background job
finishes, then flips to `bytes` + a real Content-Length — the player polls
HEAD for that flip). The remux path also accepts `start_seconds` to anchor
the job at a resume/far-seek position.

For HLS adaptive-bitrate streaming:

```http
GET /api/v1/items/a1b2c3d4-0000-7000-8000-000000000010/hls
Cookie: mariner_session=<token>
```

The optional `start_seconds` query parameter starts the lazy transcode at
that position (resume / mid-movie seek) instead of from the beginning:

```http
GET /api/v1/items/a1b2c3d4-0000-7000-8000-000000000010/hls?start_seconds=4440
```

→ Returns a JSON body with `session_id`, `master_playlist_url`, the active
`active_tiers`, the probed `duration_seconds` (the item's real total — the
playlist itself grows as the lazy transcode progresses), and `start_seconds`
(the session's transcode start). The client then requests segments from the
returned URL. Note the playlist has no `#EXT-X-ENDLIST` until the transcode
finishes, so players should anchor to the window start (e.g. hls.js
`startPosition: 0`) rather than syncing to a live edge.

**Concurrency & client identity.** Each client should send a stable
`client_session_id` (e.g. a UUID persisted per browser tab/device): starting
a session cancels only that client's previous session — quick back/forward
navigation re-opening the same tab replaces its stream instantly, while
other tabs/devices keep their sessions. The number of concurrent transcodes
is capped by the server's `[hls] max_concurrent_sessions` setting (default
1); when the cap is reached, new sessions fail with 503 `service_unavailable`
until a slot frees, and the official client retries with backoff.

**⚠️ HLS segments require authentication.** The segment-serving endpoint
(`/api/v1/hls/{session_id}/*path`) validates the session on every request.
Many native HLS players (AVPlayer, ExoPlayer, etc.) do not send cookies
by default when fetching `.m3u8` playlists and `.ts` segments. If your
player runs outside a browser context that shares cookies, you must
configure it to attach the `mariner_session` cookie to segment requests.
In-browser `<video>` elements with native HLS support automatically send
same-origin cookies.

### 3.5 Resume playback

Get the last-known position:

```http
GET /api/v1/items/a1b2c3d4-0000-7000-8000-000000000010/playback-state
Cookie: mariner_session=<token>
```

→ `200` with `{position_seconds, duration_seconds, completed}` (or `404`
if never played).

Update position as the user watches:

```http
PUT /api/v1/items/a1b2c3d4-0000-7000-8000-000000000010/playback-state
Content-Type: application/json
Cookie: mariner_session=<token>

{
  "position_seconds": 124.5,
  "duration_seconds": 8880.0
}
```

→ `204 No Content` (positions below 5% are silently dropped).

### 3.6 Guest sharing

Admins can issue time-limited share tokens scoped to a single library or
item (see the `share-tokens` tag in the OpenAPI spec). Guests access the
shared content through unauthenticated routes under `/api/v1/share/{token}`.

### 3.7 Media requests

A standard user can search the configured metadata providers and ask the
server owner for a title:

```bash
# 1. Search. Each result already carries the provider's
#    title/year/overview/poster and a viewer-scoped in_library flag. Omit
#    media_type to search movies and TV in one request (or pass movie/tv).
curl -b cookies.txt \
  'http://localhost:7797/api/v1/requests/search?query=Inception'

# 2. Submit the request (note is optional). The server re-fetches the
#    provider's lightweight display summary for the stored snapshot.
curl -b cookies.txt -X POST http://localhost:7797/api/v1/requests \
  -H 'content-type: application/json' \
  -d '{"provider":"tmdb","provider_id":"tmdb-movie-27205","media_type":"movie","note":"please"}'
```

If providers are disabled or failing, the client can fall back to
`POST /api/v1/requests/manual` with `{"title":"...","description":"..."}`. The
manual form is a UI fallback, not a general free-text path.

A user reads their own inbox with `GET /api/v1/requests` and withdraws a
pending request with `DELETE /api/v1/requests/{id}`. Admins use
`GET /api/v1/admin/requests` and
`POST /api/v1/admin/requests/{id}/resolve` with
`{"action":"added"|"declined"|"exists"}`. Requests never add media to the
library automatically.

## 4. Versioning stance

Mariner uses `/api/v1` as the current API prefix. The commitment for
third-party clients building against v1 is:

- **Additive changes are allowed without a version bump.** New endpoints,
  new optional fields on existing response objects, and new query
  parameters are safe -- your client won't break when Mariner adds
  features.

- **Breaking changes require a new version prefix** (`/api/v2`).
  Breaking changes include: removing an endpoint, removing or renaming a
  field in a response, changing a field's type or meaning, or making a
  previously-optional parameter required.

- **Error response shapes are stable.** The `{"code": "...", "message":
  "..."}` envelope won't change shape, and new error codes may be added
  but existing codes won't change meaning without a version bump.

- **Streaming endpoints** (`/stream`, `/hls`) are considered stable in
  their URL shape and response contract, but the internal transcode
  pipeline may change across releases -- clients should not depend on
  undocumented ffmpeg flags or segment naming conventions.

This stance is stated explicitly so you know what's safe to assume won't
change under you.

## 5. Going further

- Browse the **Scalar UI** at `/api/v1/docs` for interactive
  documentation of every endpoint, including request/response schemas
  and example values.
- **Subtitle tracks**: `GET /api/v1/items/{id}/subtitles` lists
  available tracks; `GET /api/v1/items/{id}/subtitles/{track_id}`
  serves them as WebVTT. Embedded tracks are **extracted and converted
  on first serve** (a one-time cost — can take tens of seconds for large
  files); the result is cached, so later requests are instant. Bitmap
  formats (PGS/VobSub) are listed but rejected at serve time (422) —
  they cannot be converted to WebVTT. Provider-downloaded tracks can be
  removed with `DELETE /api/v1/items/{id}/subtitles/{track_id}` (embedded
  and sidecar tracks cannot).
- **Offline downloads**: `GET /api/v1/items/{id}/download/options` lists the
  quality tiers available for the item (the source-aware ladder);
  `POST /api/v1/items/{id}/download` with `{ device_id, tier,
  subtitle_track_id }` transcodes and caches an offline copy, optionally
  burning in one of the item's existing subtitle tracks. `GET
  /api/v1/downloads` lists the caller's active downloads and `GET
  /api/v1/downloads/{id}/file` serves the cached file.
- **Search**: `GET /api/v1/search?q=inception&type=movie` -- ranked
  full-text search over effective titles and overviews, plus cast/crew
  names. Token and prefix matching (the last word is treated as a prefix),
  diacritic-insensitive (`amelie` finds `Amélie`), results ordered by
  relevance; library grants and the content-rating ceiling gate both the
  list and its total.
- **Favorites, collections, smart playlists**: all available under the
  tags listed in the OpenAPI spec.
