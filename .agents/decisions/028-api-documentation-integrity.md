---
id: 028
title: "API documentation integrity"
status: accepted
area: docs
date: 2026-10-04
enforced_by:
  - scripts/verify/openapi-drift.sh
  - scripts/adr/guards/adr-028.sh
---

# ADR-028: API documentation integrity

## Rule

The OpenAPI spec at `/api/v1/openapi.json` and the API overview in the
`mariner-docs` repository are the **public contract** for third-party clients.
They must never drift from the real router.

### When you add or change a route handler

1. **`#[utoipa::path]` annotation** -- Every handler exposed via a router
   MUST carry a non-stub `#[utoipa::path]` attribute with real status
   codes, response body schemas, and path/query parameters.
2. **`ApiDoc` registration** -- The new handler MUST appear in the
   `paths(...)` list of `ApiDoc` in `crates/api/src/lib.rs`. Any new
   request/response schema MUST appear in `components(schemas(...))`.
   New tag groups MUST appear in `tags(...)` in **user-journey order**
   (system → auth → me → sessions → settings → users → libraries → browse →
   items → search → genres → people → shows → music → streaming → subtitles →
   playback → favorites → collections → smart-playlists → metadata →
   enrichment → share-tokens → share → downloads -- this order is the
   reading order in the Scalar UI sidebar; `me` sits directly after `auth`
   (the signed-in caller's own self-service surface, amended MAR-155),
   `sessions`/`settings` sit with auth where the journey reaches them,
   `downloads` follows share as the last user-facing media feature, and the
   ops tags -- events, webhooks, admin, backups -- form a deliberate tail
   after it, never interleaved into the media journey).
3. **Sub-router convention** -- Every route module exposes `pub fn
   router() -> Router<AppState>` registering its full paths. `routes/mod.rs`
   composes via `Router::merge`. The `#[utoipa::path]` path string and
   the router registration MUST match exactly -- drift is a bug.

### When you change the client-facing API surface

- **`mariner-docs` API overview** -- If the change affects the worked example
  (list → browse → stream), the session/auth lifecycle, the pagination
  contract, or the versioning stance, update the guide in the `mariner-docs`
  repository.

### When you change DTOs, error responses, or status codes

- **`.agents/context.md` Router table** -- Every endpoint must appear
  in the router table with its prefix, route, method, handler, and
  OpenAPI tag.
- **`.agents/context.md` DTO list** -- Every response DTO must be listed.
- **`.agents/context.md` Error-to-HTTP mapping** -- Every new error variant
  must be documented in the mapping table.

### Tags order is intentional

The tags list in `ApiDoc` determines the order of groups in the Scalar
UI sidebar. Do not reorder casually -- the current order follows a
logical user journey. If a new tag is needed, place it where it fits in
that journey, not at the end (the one exception: ops tags -- events,
webhooks, admin, backups -- deliberately tail the media journey; see the
registration checklist above).

## Enforcement

- `scripts/verify/openapi-drift.sh` — regenerates the spec/client and fails on drift.
- `scripts/adr/guards/adr-028.sh` — enforces this decision.
