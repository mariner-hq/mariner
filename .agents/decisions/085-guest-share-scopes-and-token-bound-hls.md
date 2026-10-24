---
id: 085
title: "Guest share scopes and token-bound HLS sessions"
area: backend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/core/src/services/social/share.rs
---

# ADR-085: Guest share scopes and token-bound HLS sessions

## Rule

A guest is authenticated by a share token, not an account. The token's scope
*is* the access-control list.

### Rules

-   A share token is scoped to **exactly one** library, one item, or the whole
    server (`ShareScope::{Library, Item, Server}`); the schema `CHECK` keeps
    the three shapes mutually exclusive. A server token carries neither scope
    id and grants every library ("share my server").
-   A valid token used outside its scope is `403`; unknown / expired / revoked
    tokens are all `401`, with distinct machine-readable codes
    (`share_token_invalid` / `_expired` / `_revoked`) so the guest UI can tell
    the cases apart without parsing messages. The unknown case stays generic so
    it never confirms a token ever existed.
-   Guest HLS sessions are **bound to the token**, not to a user:
    `HlsSessionOwner` is a `User | Guest` enum, the session stores the token,
    the transcode permit keys on `guest:{token}` (one link, one cap), and every
    serve request re-validates the token so revocation cuts playback off on the
    next request.
-   Guest sessions write **no** `playback_state` row and publish **no**
    `StreamStarted` event; a guest has no per-user playback state.
-   Guests never trigger expensive work implicitly: technical-info is
    cached-only (no ffprobe), and HLS mint/direct-stream are per-token rate
    limited. The token's scope is the whole authorization check (no library
    grant, no parental restriction).
-   Every session-gated media surface gets a token-scoped sibling rather than
    reusing the authenticated one: show/season browse
    (`/share/{token}/shows/…`, `/share/{token}/seasons/…/items`) and the local
    artwork cache (`/share/{token}/{items,shows,seasons}/…/images/{kind}`).
    Each checks the entity's owning library against the token scope; a dangling
    surface that skips this is a guest-journey bug.

## Consequences

The share link is a bearer credential in the URL path; request logs redact the
token segment. A new linked media surface must add a token-scoped sibling route
rather than reusing an authenticated one.

## Enforcement

- `crates/core/src/services/social/share.rs` — the tests that prove this decision.
