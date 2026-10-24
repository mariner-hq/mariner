# Guest Sharing (MAR-036)

A lighter-weight sharing mechanism than MAR-033 accounts: an admin issues a
signed, time-limited token scoped to **exactly one library, one media item, or
the whole server**, and a guest consumes it through unauthenticated endpoints
that serve nothing outside the token's scope.

## Token model -- scope, expiry, revocation

- **Scope is exactly one library, one item, or the whole server per token**
  (schema `CHECK` in `share_tokens`). A library token grants read/stream access
  to every item in that library; an item token grants access to exactly that
  item -- it can never be used to browse the containing library (403
  `ShareTokenScopeMismatch`); a **server** token (MAR-093) grants every library
  -- the "share my server" one-button invite. An admin wanting to share several
  specific things issues several library/item tokens.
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
  unknown / expired / revoked → 401 with a distinct machine-readable code
  (`share_token_invalid` / `share_token_expired` / `share_token_revoked`) — the
  guest UI branches on the code, not the message; a valid token
  used outside its scope → 403 `forbidden`. `find_by_token` deliberately
  returns rows regardless of expiry/revocation -- `ShareService::validate`
  applies the checks so the two rejection reasons stay distinguishable.

## Token lifecycle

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

## Guest scope resolution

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

## Admin surface

`GET/POST /api/v1/share-tokens` and `DELETE /api/v1/share-tokens/{token}`
are admin-only (MAR-033's admin role gates issuance). `expires_in_seconds`
must be ≥ 60 when present (422 otherwise); a library/item token requires a
`scope_id` (422 when missing) that must exist (404), while a `scope_type:
"server"` token omits it. `list_by_creator` returns the admin's own tokens
newest-first, including revoked and expired ones -- the oversight view of
outstanding share links. The web admin panel offers a one-button "share my
server" invite (a 7-day server token) that renders the link plus a scannable
QR code (MAR-093).

## Guest HLS (MAR-082)

Guests get the same adaptive HLS path as authenticated users, bound to the
token instead of a session cookie:

- `GET /api/v1/share/{token}/items/{id}/hls` mints a session (the item must be
  in scope; per-token rate limited). The session carries the token, keys its
  transcode permit on `guest:{token}` (one link, one cap), and -- unlike the
  authenticated path -- writes **no** `playback_state` row and publishes **no**
  `StreamStarted` event (guests have no per-user state).
- `GET/HEAD /api/v1/share/{token}/hls/{session_id}/*path` serves playlists and
  segments, and `DELETE /api/v1/share/{token}/hls/{session_id}` ends a session.
  Every serve request re-validates the token, so revoking a link cuts live
  playback off on the next request.
- `GET /api/v1/share/{token}/items/{id}/technical-info` returns **cached** probe
  data only (guests never spawn ffprobe); an unprobed item falls back to HLS.

## Guest TV browse + artwork

A shared TV library is fully navigable: `GET /share/{token}/shows/{id}`
(show + seasons), `GET /share/{token}/seasons/{id}/items` (episodes), and
`GET /share/{token}/{items,shows,seasons}/{id}/images/{kind}` (the local
artwork cache, which is session-gated on the authenticated routes). Each
checks the entity's owning library against the token's scope
(`ShareService::ensure_library_in_scope`); an item token cannot browse its
containing show/season. Episodes are ordinary media items, so the guest
item/stream/HLS path plays them unchanged.

## Guest player, search, and subtitles

- **Player:** the guest player composes the **shared Mariner player chrome**
  (`PlayerTopBar`, `PlayerControls`/`SeekBar`, `PlayerPlayButton`,
  `PlayerErrorOverlay`, `SettingsPanel`, `SubtitleLayer`) and drives it with a
  guest playback engine (direct/remux/HLS from cached probe data, HLS when
  unprobed, far-seek re-mint via `start_seconds`). It shows the branded
  buffering overlay while a session is minted, a tap-to-play overlay when
  autoplay is blocked, and the real seek bar fed by the item/session duration.
  **Revocation is honest:** a 401 on a playlist/segment (or the proactive
  token poll, which also covers a paused player) re-validates the token and
  shows the revoked/expired/invalid screen — never "playback failed".
- **Subtitles:** `GET /share/{token}/items/{id}/subtitles` lists tracks and
  `/subtitles/{track_id}` serves WebVTT (the token scope is the authorization;
  guests get no parental restriction). The player renders one native `<track>`
  per servable track with an in-header selector.
- **Large libraries:** the guest grid and season episode list page with a
  "load more" button, and the library grid has a debounced title search
  (`?q=`, a `Title Contains` filter through the browse engine). Guest paging is
  50 items per page.

## Known v1 limits

- Sharing is read-only; guests get no accounts, no resume/position, no
  favorites/collections, no next-up/autoplay-next, and no party participation
  (design decision — no per-user state).
- Share tokens travel in the URL path by design (share links); request logs
  redact the token segment (`redact_sensitive_path`), same token-in-URL model.
- An admin can still only share via the web panel; the CLI/API surface is the
  same admin-only token CRUD.
