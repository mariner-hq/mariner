# Cluster 8 — Sharing & Requests (MAR-082, MAR-093, MAR-063)

> Status: active plan. Cluster 8 of the remaining-tasks audit.
> Tasks: **MAR-082** zero-setup guest share landing page, **MAR-093**
> one-button "share my server" invite flow, **MAR-063** "add via
> URL/barcode" media request.

## Decisions (locked)

- **MAR-082** — implement the full guest sharing UX, now including **guest
  HLS sessions** (most media needs HLS). Guest subtitles are **deferred**
  (documented v1 limit; the `SubtitleLayer` seam is kept for a later drop-in).
- **MAR-093** — implement a real **server-wide share scope** plus a
  one-button invite with a **real QR code**.
- **MAR-063** — **closed/deferred**. Media requests is a users-only feature
  (tracked by MAR-079). The fully-mocked guest request surface is removed and
  barcode is never built.
- Do MAR-082 before MAR-093 (both touch `share.rs` + guest routes). MAR-063
  cleanup is independent and can land early or last.

## Governing ADRs

| Area | ADR |
|---|---|
| Ids / newtypes | ADR-024 |
| OpenAPI + client codegen | ADR-028, ADR-031 |
| Web conventions, `@/`, no type escapes | ADR-031 |
| Web code organisation / i18n / theming | ADR-033 |
| Query keys centralized | ADR-046 |
| Performance is evidence-driven / lazy chunks | ADR-052 |
| Shared abstractions must earn their existence | ADR-059 |
| Security enforced server-side | ADR-061 |
| Dependencies require justification | ADR-062 |
| Large features live in feature folders | ADR-065 |
| Code organisation / crate boundaries | ADR-073, ADR-075 |
| Docs sync checklist on schema/flow change | ADR-012 |

New ADRs to write: guest HLS session ownership; server-wide share scope;
QR dependency justification (ADR-062 checklist).

## Why MAR-082 currently fails (root causes)

1. `web/src/pages/guest/GuestSharePage.tsx:12,20` hard-gates the page to the
   literal token `"demo"`; every real token hits the "expired" panel.
2. `web/src/hooks/use-guest.ts:6,9-15` returns mock items; no API call.
3. `web/src/lib/api.ts:15-28` — the session-expiry middleware redirects
   **any** non-auth 401 to `/login?reason=expired`. Guest endpoints (unknown /
   expired / revoked tokens) all return 401, so a naive wire-up is hijacked to
   login instead of showing the guest error.
4. No guest playback surface: `playerRoute` is under the auth guard
   (`web/src/router.ts:61`) and `PosterCard` is rendered with no `onClick`
   (`GuestSharePage.tsx:84`).
5. `crates/api/src/error.rs:498-500` collapses invalid tokens to
   `code:"unauthorized"`; the UI cannot branch on expired vs revoked.
6. No guest HLS; guests only get direct/transcode (`crates/api/src/routes/social/share.rs:54-60`).

## Phase 1 — Guest contract & client foundation

- **1.1** `crates/api/src/error.rs:498-500`: split invalid-token mapping into
  `share_token_invalid` / `share_token_expired` / `share_token_revoked`, still
  401. Unknown token uses the generic `share_token_invalid` (no existence
  leak). Update `docs/architecture.md:1325`. Add unit tests in `error.rs`.
- **1.2** `web/src/lib/api.ts:15-28`: exempt `/api/v1/share/` from the
  session-expiry redirect (match the existing `/api/v1/auth/` check). Keep the
  generated `web/src/lib/client.ts` untouched.
- **1.3** `web/src/test/mocks/client.ts`: add a `share` subtree to
  `createClientMockShape` (getById / items / stream / hls / technical-info) so
  guest UI tests can mock real calls.

## Phase 2 — Guest HLS backend

Hardest piece: `crates/core/src/services/media/hls.rs` is hard-wired to
`UserId` (`PlaybackRequest.user_id`, `HlsSessionOwner`). Party mode is the
precedent for a non-single-user session; mirror it with a guest discriminator.

- **2.1** Core (`crates/core/src/services/media/hls.rs`):
  - `SessionEntry` (`:276-329`): add `guest_token: Option<String>` and a
    cached `last_token_check: Option<Instant>`.
  - `HlsSessionOptions` (`:333-353`): add `guest: Option<GuestOptions>`
    (`{ token, library_id, item_id }`).
  - `start_guest_session(item_id, meta, guest, opts)`: call the low-level
    `start_session` (`:644`) with `per_user_permit_key = Some("guest:{token}")`
    and **no** user restriction; skip the playback-row write and the
    `StreamStarted` publish (`:1372-1399`).
  - `guest_session_owner(session_id, token)`: sibling to `session_owner`
    (`:1536-1611`); compares `guest_token` and re-validates the token against
    the DB at most once per `GRANT_RECHECK_INTERVAL` (30s) so revocation stops
    live playback within ~30s.
  - `can_end_guest_session` (mirror `:1454-1474`); ensure
    `cancel_sessions_for_client` (`:1423-1444`) never cross-cancels guests;
    prune `guest:{token}` from `per_user` on teardown (see `prune_party_permit`
    `:623-626`).
  - New `HlsServiceError` guest variant; map it in
    `crates/api/src/error.rs:270-308`.
- **2.2** API (`crates/api/src/routes/social/share.rs`):
  - `GET /api/v1/share/:token/items/:id/hls` — validate token + scope,
    per-token rate limit, `resolve_metadata(item, None, None)`, mint guest
    HLS, return `HlsSessionResponse`.
  - `GET`/`HEAD /api/v1/share/:token/hls/:session_id/*path` — validate token,
    `guest_session_owner`, serve.
  - `DELETE /api/v1/share/:token/hls/:session_id` — validate + end.
  - Refactor `serve_hls_file` (`crates/api/src/routes/media/hls.rs:230-319`):
    extract a `pub(crate)` disk-serving helper (traversal guard, MIME,
    dir-touch) shared by the auth and guest handlers.
  - Register new paths in the OpenAPI list (`crates/api/src/lib.rs:187-196`).
- **2.3** Guest technical-info (`GET /api/v1/share/:token/items/:id/technical-info`):
  cached summary only (no probe spawn). Absent → 404; the guest player then
  defaults to HLS.
- **2.4** Tests: extend `crates/api/src/routes/social/share.rs:462-1097` and
  `crates/core/src/services/media/hls.rs:1849-3022` — mint/serve/end,
  expired/revoked/out-of-scope, per-token cap, revocation window, no playback
  row/event.

## Phase 3 — MAR-082 guest player + pages (web)

- **3.1** New `web/src/features/guest/` (`hooks/`, `components/`, `lib/`,
  `__tests__/`) per ADR-065.
- **3.2** Hooks: `useGuestScope`, `useGuestLibraryItems`,
  `useGuestServerLibraries`, `useGuestItem`, `useGuestTechnicalInfo`,
  `useGuestHls`. Extend `guestKeys` (`web/src/lib/query-keys.ts:235-238`).
  Map error codes to expired / revoked / invalid.
- **3.3** `GuestSharePage.tsx`: remove `DEMO_TOKEN`; state machine
  `loading | library | item | server | invalid`. Make `PosterCard` clickable →
  `/share/$token/watch/$id`. New route in `guest.routes.ts` + `router.ts`.
- **3.4** `features/guest/GuestPlayer.tsx`: purpose-built orchestration (no
  auth/party/prefs/resume/next-up/subtitles). Reuse presentational components
  (`PlayerControls`, `SeekBar`, `SettingsPanel` quality section,
  `PlayerErrorOverlay`, `PlayerPlayButton`) and pure `direct-play.ts` /
  `hls-level-resolve.ts`. HLS via lazy `hls.js` + native Safari fallback;
  direct/remux via guest `stream`. End session on unmount/pagehide.
- **3.5** Tests: rewrite `GuestSharePage.test.tsx`; hook tests; `GuestPlayer`
  attach/end test; extend the mock shape.

## Phase 4 — MAR-093 server-wide scope (backend)

- **4.1** New migration `migrations/<ts>_share_server_scope.sql`: rebuild
  `share_tokens` (CHECK-rebuild pattern from
  `migrations/20261004000001_subtitle_tracks_and_downloads.sql:18-52`):
  `scope_type IN ('library','item','server')`; row CHECK allows
  `(server AND library_id IS NULL AND item_id IS NULL)`; recreate
  `idx_share_tokens_created_by`.
- **4.2** `ShareScope::Server` (`crates/db/src/models/share_token/model.rs:26-58`);
  `ShareService::create_server_token`; `validate_scope_for_item` server arm
  (`crates/core/src/services/social/share.rs:222-236`);
  `Viewer::guest_all()` (`crates/core/src/services/identity/viewer.rs:56-69`);
  `seed_share_token_server` (`crates/db/src/test_support.rs:1045-1095`).
- **4.3** API/DTO: `CreateShareTokenRequest.scope_id` optional;
  `create_share_token` `"server"` arm;
  `GET /api/v1/share/:token/libraries`;
  `get_share_library_items` accepts library+server (server requires
  `?library_id=`); `GuestShareResponse::for_server`
  (`crates/api/src/routes/dto/identity.rs:214-245`).
- **4.4** Tests: db CHECK, service, API.
- **4.5** Regen `openapi/spec.json` + `web/src/types/api.ts`.

## Phase 5 — MAR-093 web (invite + QR + server landing)

- **5.1** `share-token-utils.ts`: `SCOPE_OPTIONS` + `server`, `targetLabel`
  arm; `CreateShareTokenDialog` hides target pickers for server; `AdminSharesPage`
  uses `targetLabel`.
- **5.2** One-button `ShareServerButton` + extracted `ShareLinkSheet`
  (link, copy, expiry, revoke, **real QR** encoding `shareLink()`). QR library
  justified per ADR-062 and lazy-loaded (ADR-052). `MockQr`/party untouched.
- **5.3** Guest server landing: library cards → `/share/$token/library/$libraryId`
  browse → `/share/$token/watch/$id`.
- **5.4** Tests: server token create (no `scope_id`), invite, QR render, guest
  server landing.

## Phase 6 — MAR-063 closure, docs, verification

- **6.1** Remove guest request surface: delete `GuestRequestPage.tsx` + test;
  remove `guestRequestRoute` (`guest.routes.ts`, `router.ts`); remove
  `useGuestRequestItem`, `guestKeys.requestItem`, `mockGuestRequestItem`;
  delete now-unused guest request strings (keep `inbox`/`requestBody` used by
  `AdminRequestsPage`). `AdminRequestsPage` (MAR-079) unchanged.
- **6.2** Bookkeeping: remove MAR-063 from `TASKS.md`/ROADMAP; record closure.
- **6.3** Docs: `docs/features/guest-sharing.md` (server scope, guest landing,
  guest HLS ownership + revocation window, subtitles deferred);
  `docs/architecture.md` (schema CHECK, error table, guest HLS ownership, new
  routes); `README.md`.
- **6.4** Verification: `bash bin/gen-openapi.sh && cd web && pnpm run codegen`
  committed before verify; `bash scripts/verify.sh --all`.

## Definition of Done

- Real share links render the correct scope (library / item / server);
  expired vs revoked shown distinctly; no `"demo"`, no mock grid.
- Guests play via HLS and direct/remux; no playback rows, no `StreamStarted`,
  per-token cap, revocation kills playback ≤30s.
- One-button invite creates a server token; link + real QR in the admin sheet;
  guest browses all libraries then plays.
- Guest request page/route/mock and barcode removed; MAR-063 closed.
- OpenAPI + web client regenerated; `verify.sh --all` green; docs synced;
  ADRs written.

## Estimate

~16–22 eng-days (~3.5–4.5 weeks). Largest risk: the Phase 2 core HLS
ownership refactor.
