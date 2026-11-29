# `mariner-compat-jellyfin`

The Jellyfin-compatible HTTP adapter for Mariner (0.1.0, client-strategy
slice). It maps a deliberately small subset of Jellyfin-shaped HTTP onto
Mariner's canonical services.

It is **not** a second native API and not a fork of Jellyfin's server:

- Mariner's API, DTOs, session/auth model, and UUID identifiers stay
  canonical. Every Jellyfin-shaped type is private to this crate and converted
  at the route boundary.
- Credentials, sessions, grants, the parental ceiling, playback state, and
  favorites all live in the existing Mariner services. The adapter adds no
  password store, no token store, no SQL, and no OpenAPI surface.
- The crate is a library: a host mounts `mariner_compat_jellyfin::router(state)`
  next to the native `/api/v1` router. The routes use Jellyfin's root paths
  (`/Users/...`, `/Items/...`), so those prefixes are reserved by the host.

Jellyfin wire shapes follow the official OpenAPI document
<https://api.jellyfin.org/openapi/jellyfin-openapi-stable.json> (version
12.4.0). Authentication channels follow Jellyfin's documented
`Authorization: MediaBrowser ...` scheme plus the legacy token headers older
clients still emit.

## Supported subset (0.1.0)

| Endpoint | Behaviour |
| --- | --- |
| `POST /Users/AuthenticateByName` | Verifies credentials with `UserService::verify_credentials`, mints a Mariner session, returns it as `AccessToken` plus a `UserDto`. Wrong user and wrong password are both 401. |
| `GET /Users/Me` | The authenticated account as a `UserDto` (id, display name, admin policy). |
| `GET /Items` | Root → the viewer's libraries as `CollectionFolder`s. `parentId` = library → movies/audio as items and TV shows as `Series`. `parentId` = show or season → its episodes. Unknown parent → 404. `startIndex`/`limit` are honoured (limit capped at 200). Other Jellyfin filters are ignored, not half-applied. |
| `GET /Items/{itemId}` | Item detail from effective metadata (`Movie`, `Episode`, `Audio`), or a `Series` when the id is a show. Includes `UserData` (played position/count/favorite) on media items. |
| `GET /Items/{itemId}/Images/{imageType}` | `Primary` → poster, `Backdrop`/`Art` → backdrop, `Thumb`/`Screenshot` → still. Served through the same fetch-through artwork cache as the native routes; a cache miss without bytes is a 302 to the origin, exactly like native. |
| `GET`/`POST /Items/{itemId}/PlaybackInfo` | One `MediaSourceInfo` built from the probe row: container, size, runtime ticks, video/audio `MediaStream`s, and honest capability flags. |
| `GET /Videos/{itemId}/stream` | Direct-play bytes with `Range`/`206`/`416` support — the URL shape a Jellyfin client builds from `static=true`. Mints the resume row like the native stream route. `HEAD` is supported. |
| `POST /Sessions/Playing/Progress` | Converts `PositionTicks` to seconds and records through `PlaybackService::update_position` (the same 5%/95% floor and completion rules as native). With no known duration the report is acknowledged and dropped. |
| `POST /UserPlayedItems/{itemId}` / `DELETE` | Sets/clears `playback_state.completed` through the additive `PlaybackService::set_played`. Returns `UserItemDataDto`. |
| `POST /UserFavoriteItems/{itemId}` / `DELETE` | Adds/removes through `FavoriteService`. Returns `UserItemDataDto`. |

### Deliberately out of scope

Admin endpoints, plugin endpoints, live TV, sync/downloads, transcoding-profile
negotiation, search, collections/playlists, `/Shows/{id}/Seasons`, user
management, and everything under `/System` except what a host adds itself.
Remux and HLS are *not* mounted here; see the boundary below.

## Native-API boundary

The adapter is a transport/shape translator, not a second media server:

- **Auth**: `Authorization: MediaBrowser Token="..."`, legacy
  `X-Emby-Token`/`X-MediaBrowser-Token`, and the `ApiKey`/`api_key` query
  fallback all resolve to the same `mariner_session` row via
  `AuthService::validate_session`. No second session table.
- **Authorization**: every content route applies the viewer's library grants
  and parental ceiling through the same core helpers the native API uses
  (`Viewer`, `assert_item_grant`, `assert_item_viewable`,
  `ContentRestriction::for_session`). An ungranted or over-ceiling item is the
  same 404 as a missing one.
- **Playback**: PlaybackInfo reports `SupportsDirectPlay: true` and
  `SupportsDirectStream: false` / `SupportsTranscoding: false`. Direct-play
  bytes are served by `/Videos/{id}/stream`. Mariner's remux and HLS paths
  remain native (`/api/v1/items/{id}/stream?container=...` and
  `/api/v1/items/{id}/hls`); the adapter does not advertise a URL it cannot
  serve.
- **Artwork**: `/Items/{id}/Images/{type}` delegates to `ImageService`, the
  same cache/origin pipeline behind the native image routes.

## Known gaps (A1/A2 candidates)

1. **Login rate limiting** — the native login route throttles per (IP,
   account) through `AuthRateLimiter` owned by `api::AppState`. The adapter has
   no access to that limiter, so `POST /Users/AuthenticateByName` is currently
   unthrottled. A1: expose the limiter from core/api and share it.
2. **Device registration** — Jellyfin clients send `Client`/`Device`/
   `DeviceId`/`Version`. The adapter ignores them and creates a plain session,
   so Jellyfin devices do not appear in Mariner's device list and are not
   grouped/revocable per device. A1: map those headers onto `DeviceService`.
3. **Logout/revocation** — `POST /Sessions/Logout` is not implemented; a
   Jellyfin logout does not destroy the Mariner session (it expires normally).
4. **Remux/HLS transport** — the native services exist (ADR-069), but the
   adapter does not mount `/Videos/{id}/master.m3u8` or a remux bridge; it
   would need `HlsService`/`RemuxService` in the adapter state and a Jellyfin
   playlist/segment URL scheme. A2.
5. **Discovery endpoints** — real clients usually call `/System/Info/Public`
   (and often `/Users/{id}/Views`, `/Items/Latest`, `/Items/Resume`) before
   anything else. Those are outside the 0.1 hard scope; a client that requires
   them needs A1 additions.
6. **Artwork types** — `Logo`, `Banner`, `Disc`, `Box`, `Menu`, `Chapter`, and
   `Profile` images are not modelled by Mariner's artwork cache and return 404
   (poster/backdrop/still only).
7. **Show-level user state** — Mariner favorites/played state are file-level,
   so a `Series` object carries no `UserData`. Only media items (movies,
   episodes, tracks) toggle.
8. **Filters and additional browse scopes** — `searchTerm`, `includeItemTypes`,
   `filters`, `isPlayed`, `sortBy`, and the other compound query parameters are
   ignored. Unsupported parents are 404, never a misleading empty page.
9. **Binary wiring** — this crate ships the router and tests; mounting it in
   `crates/mariner` (prefix reservation, config for the server id, image cache
   construction) is a separate wiring change.

## Verification

```sh
cargo fmt --all
cargo clippy -p mariner-compat-jellyfin --all-targets -- -D warnings
cargo test -p mariner-compat-jellyfin
```

The tests use axum `oneshot` against an in-memory/file-backed migrated SQLite
database and cover login + `/Users/Me`, item browse/detail mapping, artwork
type mapping, PlaybackInfo, progress, favorite/played toggles, and direct-play
byte ranges.

## Wiring example

```rust
let state = JellyfinState::new(pool.clone())
    .with_write_actor(&write_actor)
    .with_images(image_service)
    .with_server_id("mariner");
let compat = mariner_compat_jellyfin::router(state);
```
