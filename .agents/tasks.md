# Task Queue

> **Scope legend.** Tasks under `## Active` carry a `Scope:` line
> (backend / frontend / mixed / infra). It decides which
> `scripts/verify.sh` gates (ADR-032) and which doc-sync checklist in
> AGENTS.md apply.

## Active

## WriteActor: Single-Writer Architecture

Scope: backend

Status: **Day 1-10 complete** (core implementation). Remaining: Day 11-14
(sweep/CI enforcement, load test, docs/architecture.md update).

### Implemented

- [x] Day 1 — `activity_feed` separation: `events_path` config, `init_event_pool`,
  wired in `main.rs` (ActivityFeedService on events_pool)
- [x] Day 2 — `BEGIN IMMEDIATE` + `busy_timeout` on pool connections
- [x] Day 3-4 — `WriteActor` module: `WriteCommand` enum, `WriteError`,
  `WriteActorHandle`, priority channels, batching, `catch_unwind` recovery,
  unit tests
- [x] Day 5-10 — Migrate enrichment: `EnrichItem`/`EnrichShow` commands built
  by `EnrichmentService`, applied atomically by actor. Migrate probe:
  `ProbeItem` command. Migrate scan batch ops: `InsertBatch`,
  `UpdateSizeMtimeBatch`, `ClearMissingBatch`, `MarkMissingBatch`.
  `new_for_test()` constructors keep tests green (868 passing).

### Pending

- [x] Migrate `webhook_config` entity: repo, service, test_support, AppState injection
  via `with_write_actor` builder (MAR-048).
- [x] Migrate `user_library` entity: grant/revoke/set_libraries/delete_by_user
  through WriteActor with `send_high` (MAR-033). Idempotent grant catches UNIQUE
  violation at repo layer.
- [x] Migrate `user` entity: insert/update/delete/link_oidc/PIN state ops through
  WriteActor (MAR-032/033/034). `update` and `record_pin_failure` use read-back
  pattern. Added `with_write_actor_all()` to `AppState` for centralized handle
  injection. Cascaded to PlaybackService, BrowseService, CollectionService,
  FavoriteService, ShareService, AuthService, SmartPlaylistService,
  SearchService, ShowService, MusicService, OidcService.
- [x] Migrate `share_token` entity: `insert`/`revoke` through WriteActor via
  `send_high` GenericInsert/GenericUpdate (MAR-036). `revoke` preserves the
  `revoked_at IS NULL` guard with a read-back-first check. `ShareService` write
  call sites use `self.wa()`.
- [x] Migrate `favorite`: `add`/`remove` via GenericInsert/GenericDelete (send_high).
- [x] Migrate `playback_state`: `upsert` via GenericUpsert + read-back (send_high).
- [x] Migrate `session`: `insert`/`delete`/`delete_by_user` via generics; added
  dedicated `WriteCommand::ActivatePinOverride` + `DeleteExpiredSessions` for
  column-to-column SET and inequality filters.
- [x] Migrate `collection`: `insert`/`update_name`/`delete`/`add_item`/`remove_item`/
  `update_item_position`/`reorder_items` (two tables; reorder delegates per-item).
- [x] Migrate `download`: `insert`/`delete_by_id` via generics.
- [x] Migrate `metadata_override`: `apply_override` via GenericUpsert (UNIQUE),
  `clear_override` via GenericDelete; `OverrideService` gained with_write_actor.
- [x] Migrate `smart_playlist`: `insert`/`update`/`delete` via generics.
- [x] Migrate `subtitle`: `insert_or_ignore` (catch UNIQUE), `mark_extracted`,
  `mark_converted`; `SubtitleService` gained with_write_actor.
- [x] Migrate `library` entity: `insert`/`update`/`set_scan_status`/
  `record_scan_completed` via GenericInsert/GenericUpdate; `delete_cascade` via a
  new dedicated `WriteCommand::DeleteLibrary` variant (multi-table atomic).
  `LibraryService` gained `with_write_actor`; wired in `with_write_actor_all`.
- [x] Migrate `trickplay`: `store_trickplay_data` via `GenericUpsert` + read-back
  (single-table — no new variant needed). `TrickplayService` gained
  `with_write_actor`, wired in `build_trickplay_service`.
- [x] Migrate `media_item` single-item writes: `insert` (GenericInsert +
  construct return), `update`/`update_size_mtime`/`mark_missing`/`clear_missing`
  (GenericUpdate + read-back), `delete` (GenericDelete). Batch ops
  `insert_batch`/`update_size_mtime_batch`/`clear_missing_batch`/
  `mark_missing_batch` now send `WriteCommand::InsertBatch`/`UpdateSizeMtimeBatch`/
  `ClearMissingBatch`/`MarkMissingBatch`; scanner rewired via `ScannerService::with_write_actor`.
- [x] Fix the scan-batch `WriteCommand` handlers (they were broken and never wired):
  `execute_insert_batch` dropped nested BEGIN/COMMIT and now returns rows-affected;
  `execute_update_size_mtime_batch`/`execute_clear_missing_batch`/
  `execute_mark_missing_batch` corrected to `size`/`mtime`/`missing_since` columns
  matching `models/media_item/repo.rs`.
- [x] `scaffold_tv_hierarchy` (scanner) migrated to a new typed-reply
  `WriteCommand::ScaffoldTvHierarchy` variant — the actor does the atomic
  find-or-insert of `tv_shows`/`tv_seasons` and returns the
  `(normalized_title, season) → SeasonId` map. No pool transaction remains.
- [x] Eliminated every single-line `sqlx::query` write outside the actor
  (the §5 grep is now ZERO outside `write_actor.rs` + `activity_feed`): removed
  the dead `delete` functions, inlined the actor-invoked `clear_genres_for_item`/
  `clear_cast_for_item`/`clear_crew_for_item`, migrated the CRUD `delete` fns to
  `GenericDelete`, rewrote `technical_info::store_probe_result` to send
  `ProbeItem`, and routed the two raw-SQL test helpers through the actor.
- [x] Inlined the remaining actor-invoked write SQL into `write_actor.rs`
  (option a): removed `media_metadata::{insert,update,upsert_from_provider}`,
  `tv_show`/`tv_season`/`artist`/`album`/`genre`/`person` write fns and
  `media_item` linkages; their SQL now lives in the actor's linkage/genre/cast/
  crew handlers + generic commands. Migrated every `test_support` seed factory
  to actor-backed commands, rewired `crates/api` route tests to pass
  `&db.handle`, and fixed `upsert_media_metadata` id/created_at read-back.
  Workspace tests green (1134), clippy/fmt clean, `scripts/verify.sh` passes.
- [x] Day 11-12 — Added the §5 write-SQL grep to `scripts/verify.sh`; verified
  `activity_feed` is the only table on `events.db` (added idempotent
  `CREATE TABLE IF NOT EXISTS activity_feed` to `init_event_pool` + a
  repo-backed test).
- [x] Hardening (review follow-up): added `WriteError::is_unique_violation()`
  (replaces four fragile `msg.contains("UNIQUE")` matches in favorite/library/
  subtitle/user_library), added `WriteError::InvalidCommand` (replaces the
  `assert_eq!` panics in the generic commands), and amended ADR-014 with the
  single-writer write-path exception.
- [ ] Day 13-14 — Full load test (two libraries, 8-worker enrichment+probe,
  activity feed live, 10 clean runs) still needs a real media library + provider
  keys. Scan write-path smoke test is recorded in `docs/benchmarks.md` (2000
  files: 23 ms cold / 20 ms incremental, 0 issues). `docs/architecture.md`
  WriteActor section is done. Plan archive pending the load test.

See: `docs/plans/write-actor.md`

## MAR-074: Web UI

Scope: mixed (rust + web) — API surface, static serving, and the SPA itself.

### Context

39 backend tasks have shipped (~90 REST endpoints, SSE events, HLS,
subtitles, trickplay, downloads, auth/OIDC, multi-user, parental controls,
guest sharing). The backend is functionally rich but has zero user-facing
surface — the entire product is invisible. This task creates the baseline
web UI shell, framework, and conventions that all of Phase 3 (MAR-076 →
MAR-097) builds on.

### Description

Add a `web/` directory at the repo root containing a **Vite + React +
TypeScript + Tailwind + shadcn/ui** SPA, served by the `mariner` binary in
production and proxied through Vite's dev server in development. The API
client is generated from the existing compile-time OpenAPI spec
(`openapi-typescript` + `openapi-fetch`) — no hand-written API types.
Server state sits in TanStack Query (React Query v5), routing in TanStack
Router.

### Design decisions — stated explicitly

1. **Mono-repo.** `web/` lives alongside `crates/` in the same repo. The
   `Cargo.toml` workspace does not touch `web/`; the Rust toolchain rule
   ("Cargo only") remains scoped to `crates/`. `web/` gets its own
   `package.json` / `pnpm-lock.yaml` / `tsconfig.json` with comparable
   discipline (strict TypeScript, `pnpm run lint` / `pnpm run test`, no
   `any` without a comment).

2. **React, not a Rust-UI framework.** React + React DOM, no Next.js /
   Remix (SSR adds complexity with no benefit — this is a self-hosted
   single-page media server, not a public website needing SEO).

3. **OpenAPI-generated API client, no hand-written types.**
   `bin/gen-openapi.sh` dumps the compile-time utoipa spec (via the binary's
   `--dump-openapi` flag) into `openapi/spec.json` (checked in).
   `openapi-typescript` regenerates `web/src/types/api.ts` from it — no URL
   fetching, no running server. `openapi-fetch` provides the typed `fetch()`
   wrapper. TanStack Query wraps it for caching, refetching, and mutation
   invalidation.

4. **Production serving.** The `mariner` binary serves `web/dist/` at
   `GET /` with a fallback SPA handler (any unmatched non-API route serves
   `index.html`). Tower's `ServeDir` handles this. The binary warns (doesn't
   fail) if `dist/` is missing so dev workflows still work. `Dockerfile`
   gets a multi-stage build: `node:lts` builds `web/`, then copies `dist/`
   into the runtime image. `release.sh` runs `cd web && pnpm run build`
   before packaging.

5. **Same harness, extended.** One `.agents/` directory, one ADR sequence,
   one task list. Frontend-specific conventions (component structure, state
   management, testing) become a new ADR in the same sequence — not a
   parallel doc set. `.agents/context.md` gains a `## Frontend` section.

6. **Session model (httpOnly cookie, no client-side tokens).** The SPA does
   not store or manage a token. Authentication rides entirely on the
   httpOnly session cookie set by `POST /auth/login` — the cookie is
   included automatically on every same-origin `fetch()` call (credentials:
   "same-origin" is the browser default for same-origin requests, no
   explicit config needed). `GET /auth/me` on mount determines the
   logged-in user; a 401 response triggers the login screen. There is no
   token in memory, localStorage, or sessionStorage. This is not a frontend
   decision — it's a direct consequence of MAR-032's server-side session
   model and the SPA being same-origin-served from the `mariner` binary.

7. **Shared real-time.** `GET /api/v1/events` (SSE, MAR-048) is consumed
   by the UI via `EventSource` + a TanStack Query integration that patches
   the cache on incoming events rather than polling — this is how party
   mode (MAR-049) and activity feed updates reach the client without a
   refresh.

### Out of scope

- Mobile app (React Native or otherwise)
- PWA offline support (beyond what the browser cache provides natively)
- Chromecast casting (MAR-075 — builds on this)
- Any Phase 3 UI feature (MAR-076 → MAR-097 — they land on this shell)
- Server-side rendering / static generation
- Internationalization framework (MAR-088 — but the shell shouldn't block
  it: put user-facing strings in a single module, even if English-only for
  now)

### Acceptance criteria

> **Status (2026-08-07): ALL SCREENS TRANSLATED + PRE-SWAP CLEANUP DONE.**
> The pipeline-first scope
> shipped (2026-08-05); the full design set (`designs/screens/`, 114 screens
> across 17 areas) is now translated to React with dummy data — every
> screen a faithful port of its `code.html` export, ADR-033-compliant
> (strings module, mock fixtures typed against the generated OpenAPI types,
> page→component split, tests per route). A cleanup session (2026-08-07)
> closed the review findings: **DEMO_MODE removed** (the session flow is
> always the real one — MAR-032), dropdown menus follow the full APG
> menu-button pattern (arrows, Escape, focus return, close-on-select),
> shared `ArtImage` (lazy decoding + on-error fallback), lazy-loaded
> low-traffic flows, every hook tested (169 tests / 101 files), tabs
> roving-tabindex, timer cleanup, and the SortMode/key dedup.
> **Second review round (2026-08-07, 3 parallel audits, all findings fixed):**
> timestamp units (activity/devices/requests now absolute epochs), skip-intro
> gating, scan thresholds, admin form state keyed by id, shared activity
> read-state (bell + page via query cache), Popover primitive (bell no longer
> a fake `role=menu`), hardened Dialog/DropdownMenu focus handling, settings
> tabs functional, ~20 new `strings.ts` keys (zero literals), mock types
> re-exported through hooks, dead controls wired or removed, `href="#"`
> links gone. Tests now 178 (Dialog focus/trap, menu Tab/wrap, skip-intro).
> Note: TanStack Query 5.101 + React 19.2 doesn't re-render `useQuery` on
> direct cache writes — `hooks/use-query-cache.ts` covers it; prefer
> invalidateQueries-driven mutations at the swap.
> What remains
> is the API swap:
> wiring the generated client into the hooks so screens read real data
> (stream/HLS/subtitles/trickplay, SSE activity, mutations).
> **Auth flow UI (designs area 01) completed 2026-08-07:** first-run
> registration routing (probe-based zero-users detection, P1.3), the
> session-expired banner + redirect-back (P1.5), register-screen polish
> (strength hint, admin reassurance, local-auth note), and removal of the
> dead SSO button (it 503'd while OIDC was unwired). PIN gate
> (P1.6) deferred: restricted items are 404/absent on the backend, so the
> gate is unreachable until kid-mode (P2.3/P3.8) semantics land.
> **Review fixes (2026-08-08):** register's 422 (probe = registration open)
> now documented in the OpenAPI spec and regenerated into the client;
> `isSafeRedirectPath` hardened against C0-control open-redirect tricks
> (tab/LF/CR normalize to "//host"); AuthGuard no longer labels anonymous
> visits as session-expired (only real mid-session 401s carry the banner);
> first-run probe cached 5 min; auth-screen logo sized 200×200 (h-50 w-50).
> **Round 2 (2026-08-08):** register's 422 documented in
> `docs/api-getting-started.md`; AuthGuard redirect-param construction and
> the plain-success login navigation now covered by tests; native
> Enter-to-submit mechanism tests added for both auth forms (button is
> type=submit inside the form — no key handlers). Enter-on-login is
> intercepted by the password manager's autofill popup — expected browser
> behavior, not a code issue.
> **OIDC wired in the binary (2026-08-08):** `main.rs` now calls
> `OidcService::from_config` + `state.with_oidc` when `[oidc]` is set
> (MAR-037) — provider discovery runs at startup. Permanent
> misconfiguration (invalid issuer URL, missing client_id) fails fast;
> a transient discovery failure (IdP unreachable at boot) logs a warning
> and disables SSO rather than blocking startup. The SSO entry point
> (login-page button or auto-redirect) is the pending follow-up.

- [x] `web/` directory exists with `pnpm install && pnpm run dev` producing
      a dev server on `localhost:5173` that proxies `/api` to the mariner
      binary
- [x] `pnpm run build` produces `web/dist/` that the mariner binary serves
      at `/` with SPA fallback (any unmatched non-API route returns
      `index.html`; unmatched `/api/*` paths return JSON 404)
- [x] Login flow works end-to-end (session cookie,
      `/auth/login` → `/auth/me` → protected routes; verified via curl)
- [x] Home screen renders the authenticated shell with an empty-state
      placeholder (library grid deferred — the endpoints exist)
- [x] Item detail page renders metadata, cast, genres from the real API
      (M2, 2026-08-14 — loading skeleton, gradient backdrop, optimistic
      favorite toggle; was dummy data). Review round (2026-08-15): TV
      show detail flow (`/show/$id` seasons → episodes), genre browse
      (`/genre/$id`), person pages (`/person/$id`), related-content row,
      probe-info + overrides display, clickable/title-cased genre chips.
- [x] Search works from a search bar → `/search?q=...` (dummy data)
- [ ] Video playback: real direct-play/HLS/WebVTT streaming — player
      chrome is done (`/player/$id`), media is still simulated
- [ ] Trickplay seek-bar previews against the real manifest/sprite —
      previews render from seeded mock frames
- [x] Continue-watching row renders with resume positions (mock progress)
- [ ] Activity feed live-updates via `EventSource` on `/api/v1/events` —
      feed renders from mock entries; SSE cache-patching is the API-swap step
- [x] All TanStack Query calls use the generated OpenAPI types — no
      hand-written `interface` for API shapes
- [x] `scripts/verify.sh` runs `cd web && pnpm run lint && pnpm run test`
      when `web/` exists
- [x] `Dockerfile` builds the frontend and serves it (`docker-compose.yml`
      needs no change — `/app` volume conventions unchanged)
- [x] AGENTS.md toolchain section updated: Cargo-only rule scoped to
      `crates/`, `web/` conventions added
- [x] `.agents/context.md` gains a `## Frontend` section
- [x] `.agents/decisions.md` records an ADR for every decision under
      "Design decisions" above — one ADR (ADR-031), not one per bullet
- [x] `docs/architecture.md` updated: request lifecycle → static serving
      path; deployment docs updated for the new build step
- [x] `mariner.toml.example` — N/A: no `[web]` config field added
      (deliberately, per design decision §4; `web/dist` is a fixed convention)

### Deferred follow-ups

- **API swap** (the real integration): wire `hooks/use-*.ts` to the
  generated client — library/search from real endpoints (detail, the
  favorites mutation, show detail, genre + person browse shipped M2 /
  review round 2026-08-14/15; search shipped M3+M4 2026-08-15 — debounce,
  pagination, and the people section with cast/crew matching; M4.1/M4.2
  (shows-as-whole + client-side tab switching) and the M4.3 review round
  (show-branch restriction, tab-specific empty states, progress-map memo)
  landed same day; M4.4 second review round (state-by-id pairing,
  pagination-aware empty states, refetch no-duplicate) also same day; M5
  polish round also 2026-08-15 (people search ordered by credits, genre +
  person listings roll episodes up into shows, unified hover overlay +
  ambient-poster default, skeletons on every browse surface, cast/crew +
  season-name capitalization)), the
  player's direct-play/HLS/WebVTT/
  trickplay, SSE `/events` cache-patching, and the remaining mutations
  (collections, playback state). Mock fixtures are already typed against
  the generated OpenAPI types, so this is mechanical.
- Playwright e2e suite (login → browse → play) — **swap-gated**: cannot
  run until the session flow has a real backend to log into.

**Swap-gated contract (written, from the 2026-08-07 cleanup review):**
items that must NOT be done against mock data, so they land with the swap
or at real scale — not before:

1. **Form validation** (zod/react-hook-form or plain) — meaningless until
   real API constraints exist; `required` today is the correct bar.
2. **Admin-flow behavior depth** (the ~40 render-smoke-only pages) —
   behavior tests against mock would test mock interactions; ADR-013's
   "solid cases" close against real endpoints.
3. **Prefetching + virtualization** — pays off at real library scale
   (10k+ items), not 13 fixtures.
4. **Player position-context split** — the 1 Hz simulated tick is already
   isolated from the chrome via stabilized actions + memoized leaves; the
   real split happens around `<video>`/HLS events at the streaming swap.
5. **Inter font bundling** — design-system.md §4 explicitly says "no font
   bundling in v1; web may load Inter at runtime"; the Google Fonts link in
   `index.html` is that sanctioned mechanism (self-hosted woff2 is a
   post-v1 option).
6. **Search debounce** — per-keystroke `useSearchResults` recompute is
   trivial on fixtures and URL sync uses `replace: true` (no history
   spam); a debounced query/deferred value lands with server-backed search.

Each becomes its own task entry under Phase 3 when the designs land.

### Key constraints from existing ADRs

- **ADR-028:** OpenAPI spec is the public contract — the generated
  TypeScript types must be regenerated when backend endpoints change,
  checked in, and never hand-edited
- **ADR-018:** Test coverage is mandatory — Vitest for unit/component
  tests, Playwright for e2e smoke (login → browse → stream)
- **ADR-029:** The Docker image must remain dual-license compatible — no
  GPL-licensed npm packages

### Dependencies

- MAR-048 (SSE `/events` — needed for live activity feed)
- None of the Phase 1 backend tasks block this — the API surface
  already exists


## Backlog
 
## Phase 1 -- Pure backend (no UI surface)

- MAR-049: Server-authoritative party mode (shared playback sessions, with watch-together ready-check start gate)
- MAR-050: Transcode-reason transparency (why this file is transcoding)
- MAR-051: Live TV / DVR (tuner + EPG) -- flagged v2, not v1
- MAR-052: QR-code device pairing
- MAR-053: Per-profile automatic subtitle language memory
- MAR-054: Smart unconfigured home screen ordering
- MAR-055: "On this day" home-video resurfacing
- MAR-056: Expiring-content calendar view
- MAR-057: One-tap "send to TV" handoff
- MAR-058: Household activity presence (opt-in "who's watching where")
- MAR-059: Auto-generated pre-resume recap (metadata-sourced, non-AI, spoiler-safe)
- MAR-060: Smart duplicate-file detection with merge prompts
- MAR-061: Import wizard from Plex/Jellyfin/Emby
- MAR-062: Idle/energy shutdown scheduling for home server hardware
- MAR-063: "Add via URL/barcode" media request
- MAR-064: Accessibility audio-description track support
- MAR-065: Local network auto-discovery for mobile app
- MAR-066: Simple parental screen-time limits (separate from content rating)
- MAR-067: Per-library scan schedule (nightly/weekly, not just manual/on-demand)
- MAR-068: Bulk metadata edit (apply a genre/rating/collection fix across many selected items at once)
- MAR-069: Watch-time stats per user (simple "you watched X hours this month" summary)
- MAR-070: Chapter marker browsing/jump-to-chapter UI (backend marker support)
- MAR-071: Configurable default subtitle/audio track rules
- MAR-072: Storage location move/migrate helper
- MAR-073: Simple bandwidth cap setting for remote streams
## Phase 2 -- Scaffolding UIs (baseline UI shell/framework needed before anything else can build on it)
 
- MAR-075: Chromecast casting support
## Phase 3 -- Mixed backend + frontend (meaningful work on both sides in the same task)
 
- MAR-076: Metadata match confidence UI (surfacing needs_review)
- MAR-077: One-click setup wizard with auto-detected folders
- MAR-078: Plain-language error messages
- MAR-079: "Request something" inbox for non-admin users
- MAR-080: Automatic "what's new" weekly digest
- MAR-081: Kid-safe simplified home screen mode
- MAR-082: Zero-setup guest share landing page
- MAR-083: Gesture-based mobile remote control
- MAR-084: Plain-English storage/health dashboard
- MAR-085: Auto-generated movie night shuffle ("surprise me" queue)
- MAR-086: Photo-based cast recognition browsing
- MAR-087: One-tap "fix this" metadata re-match button
- MAR-088: Multi-language UI with auto device-locale detection
- MAR-089: Grandparent mode (large-text, high-contrast, minimal UI)
- MAR-090: Plain-language backup/restore wizard
- MAR-091: Family profile avatars with PIN-free quick-switch
- MAR-092: Guided first-scan progress with plain-language stages
- MAR-093: One-button "share my server" invite flow
- MAR-094: Read-only public library page
- MAR-095: Media file health check (flags surfaced in UI)
- MAR-096: Client device management screen
- MAR-097: First-run guided tour / onboarding checklist
## Phase 4 -- Fully frontend (polish on top of already-existing backend capability)
 
- MAR-098: Plain-language roadmap/changelog screen
- MAR-099: Custom home screen row builder

## Release tooling (infra, no UI surface)

- MAR-100: GPG signing of release artifacts -- SHA-256 checksums shipped since MAR-040 (ADR-029); signing waits on a release-key decision first

---
## DE-SCOPED


## MAR-045: Skip intro/credits (chapter/marker-based)

### Context

Chapter/marker-based, not fingerprint-based -- a meaningfully smaller
scope than Jellyfin's intro-skip plugin (which can use audio
fingerprinting against a shared database). This task uses only markers
Mariner can derive locally: embedded chapter data or manually-set
markers, not cross-library fingerprint matching.

### Description

1. **Embedded chapter detection** via ffprobe (extending the existing
   MAR-021 probe) -- many files, especially TV rips, already carry
   chapter markers that can identify intro/credits boundaries by
   position/naming convention (e.g. a chapter literally named "Intro").
2. **Manual marker override**: since not every file has usable embedded
   chapters, allow an admin/user to manually set intro-start/intro-end/
   credits-start timestamps for an item, stored alongside the probed
   data -- following the same override-doesn't-get-silently-clobbered
   principle as MAR-012's metadata overrides.
3. **Player-facing endpoint** returning the skip-relevant timestamps for
   an item, consumed by a "Skip Intro" / "Skip Credits" UI button.

### Design decisions -- stated explicitly

- **No audio/video fingerprinting in v1.** This is explicitly a smaller
  bet than Jellyfin's plugin -- no shared fingerprint database, no
  cross-library "this is definitely the same intro as episode 2"
  matching. Only embedded chapter markers and manual overrides. Flagged
  explicitly so it reads as a deliberate scope decision, not a missed
  opportunity to match Jellyfin's plugin capability.
- **Manual markers follow the override precedent (ADR-011)**: a manually
  set marker is never silently overwritten by a later re-probe that
  finds embedded chapter data -- same non-destructive principle as
  MAR-012.

### Out of scope

- Audio/video fingerprinting-based intro detection
- A shared community fingerprint database
- Automatic detection heuristics beyond named/positioned chapter markers

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: embedded chapter data correctly identifies intro/
      credits boundaries when present and named/positioned
      unambiguously, a manual override is never clobbered by a
      subsequent automated probe, an item with neither embedded nor
      manual markers returns a clean "no skip data" response rather
      than a guess
- [ ] `.agents/context.md` updated with the no-fingerprinting scope
      decision and the override-precedence rule

### Key constraints from existing ADRs

- ADR-006, ADR-011 (override non-destructiveness), ADR-012, ADR-013,
  ADR-014

### Dependencies

- MAR-021 (ffprobe chapter extraction)
- MAR-012 (override pattern being extended here)

__

## MAR-041: Donation/support page setup

### Context

Consistent with the project's "no paywalled features ever" stance --
donations fund the project without gating any functionality behind them.
This is a small, standalone task.

### Description

1. A simple donation/support page (static content, likely folded into
   the eventual web UI's about/settings area, or a standalone page
   pre-Web-UI).
2. Links to whichever donation platform(s) are chosen (GitHub Sponsors,
   Open Collective, Ko-fi, etc. -- platform choice is a product decision
   outside this task's scope to make on the user's behalf).
3. Clear, explicit statement on the page itself that donations never
   unlock features -- consistent with, and reinforcing, the project's
   stated positioning against Plex Pass-gated features.

### Design decisions -- stated explicitly

- **No in-app payment processing.** Links out to external donation
  platforms only -- Mariner never handles payment data directly. This
  keeps PCI/compliance scope at zero and is consistent with a
  self-hosted project having no reason to touch financial data.
- **The "donations never gate features" statement is explicit copy on
  the page**, not just an implicit policy -- stated as a trust-building
  signal, not left for users to infer.

### Out of scope

- In-app payment processing of any kind
- Donor recognition/perks systems
- Choosing the specific donation platform(s) -- a product decision, not
  an engineering one

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes (if implemented as a served
      route rather than pure static content)
- [ ] Page renders correctly and links resolve
- [ ] Explicit "no paywalled features" statement present on the page
- [ ] `.agents/context.md` updated noting where the page lives (standalone
      vs. folded into MAR-074's web UI)

### Key constraints from existing ADRs

- None beyond general doc-sync (ADR-012) if content changes later

### Dependencies

- None (can ship before or independent of MAR-074's web UI)

---


## MAR-043: Benchmark suite (scan speed, idle RAM) vs Jellyfin

### Context

`benchmarks.md` already has a working `mariner-bench` harness and real
scan-speed numbers (6,193 files in 48ms) against Mariner's own north
star. What's explicitly still missing, per that doc: idle RAM
measurement (flagged ⏳, deferred to this task) and any actual
side-by-side comparison against Jellyfin -- everything recorded so far is
Mariner-only.

### Description

1. **Idle RAM measurement**, closing the gap `benchmarks.md` names
   directly: sample `/proc/self/status` RSS for the running server
   process at idle, separate from the scan-bench binary's own
   measurement (the doc notes these need to run separately).
2. **A real Jellyfin-comparison harness**: same dataset (the existing
   6,193-file Movies/TV Shows library), same hardware, run against a
   comparably-configured Jellyfin instance for scan time and idle RAM.
3. **Fair-comparison methodology stated up front** -- the existing bench
   doc already flags that Mariner's 48ms is filesystem-scan-only and
   explicitly "not comparable to Jellyfin/Plex's scan time which
   includes metadata/ffprobe work Mariner hasn't added yet at that
   point." This task must compare like-for-like: either both tools'
   pure filesystem scan (if Jellyfin's can be isolated) or both tools'
   full scan+enrichment path, not Mariner's fast path against Jellyfin's
   slow path.
4. Publish results in the same `benchmarks.md` format/rigor already
   established -- recorded runs with real commands and output, not
   summarized claims.

### Design decisions -- stated explicitly

- **Comparison must be like-for-like or explicitly caveated when it
  can't be**, following the existing document's own precedent of
  flagging what's and isn't comparable rather than letting a favorable
  number stand unqualified. If Jellyfin's scan can't be cleanly isolated
  from its metadata fetching, the doc says so explicitly rather than
  publishing a misleading headline number.
- **Same hardware, same dataset, documented environment** -- reusing the
  existing NAS environment and the same 6,193-file dataset
  already benchmarked, so results are directly comparable to Mariner's
  own existing numbers, not a new dataset that can't be cross-referenced.

### Out of scope

- Streaming/transcoding throughput comparison (a different, harder
  benchmark -- separate future task if pursued)
- Comparison against Plex/Emby (Jellyfin only, per the task title)
- Continuous/automated regression benchmarking in CI -- this is a
  point-in-time comparative measurement

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Idle RAM measured and recorded against the ~20MB north star,
      closing the ⏳ gap in `benchmarks.md`
- [ ] Jellyfin comparison run recorded with the same rigor (real
      commands, real output, environment documented) as existing runs
- [ ] Any non-like-for-like aspect of the comparison explicitly flagged
      in the write-up, not glossed over
- [ ] `benchmarks.md` updated in place, preserving its existing format

### Key constraints from existing ADRs

- ADR-009 (perf-sensitive tasks checked against north-star numbers)

### Dependencies

- MAR-004/005 (scanner), MAR-024 (enrichment, for full-path comparison
  if pursued)
- Existing `mariner-bench` harness and dataset

---

## MAR-047: Cross-server watch-state sync

### Context

Smaller-scope, Trakt-style: syncing watch state (not full libraries)
across two separate Mariner instances -- e.g. a home server and a
travel/secondary server -- rather than any kind of clustering or shared
storage.

### Description

1. **Pairing mechanism** between two Mariner instances -- likely reusing
   the token-based approach already established for guest sharing
   (MAR-037/036), scoped instead to server-to-server sync rather than
   guest access.
2. **Sync payload**: playback state (MAR-025) and favorites (MAR-022)
   for matching items -- matching is the hard part, see design decision
   below.
3. **Periodic or triggered sync**, not necessarily real-time -- a
   background job or an on-connect reconciliation, not a persistent
   live link between servers.

### Design decisions -- stated explicitly

- **Item matching across servers uses external provider IDs (TMDb/TVDb/
  MusicBrainz IDs already stored via MAR-024's enrichment), not
  filenames or local database IDs.** Local IDs are meaningless across
  two independent databases; provider IDs are the only stable
  cross-server identity a matched, enriched item has. An unmatched
  (never-enriched) item on either side simply can't sync -- stated
  explicitly rather than attempting fuzzy filename matching, which
  would be unreliable.
- **Sync is watch-state only, not library/file sync.** This task does
  not move media files or metadata between servers -- only playback
  position and favorite status for items that independently exist
  (and are independently enriched) on both.
- **Last-write-wins on conflicting state**, consistent with MAR-025/048's
  established precedent -- no merge logic for a position update that
  happened on both servers before a sync ran.

### Out of scope

- Any form of media file transfer between servers
- Real-time/live sync (this is periodic/triggered reconciliation)
- Syncing anything beyond playback state and favorites (no collections,
  no smart playlists, no user accounts)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: two servers with the same item (matched via shared
      provider ID) correctly sync playback state, items unmatched
      between servers (different provider ID or unenriched) are
      correctly skipped rather than mismatched, conflicting state
      resolves last-write-wins, pairing token follows the same
      revocation/expiry model as MAR-037's guest tokens
- [ ] `.agents/context.md` updated with the provider-ID matching decision
      and its "unenriched items can't sync" consequence

### Key constraints from existing ADRs

- ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-024 (enrichment -- provider IDs are the matching key)
- MAR-025 (playback state), MAR-022 (favorites)
- MAR-037 (token model being reused for pairing)

---

## Done
- MAR-001: Project scaffolding and repo structure
- MAR-002: Core configuration system
- MAR-003: SQLite schema design (media, users, libraries)
- MAR-003-1: Codify repository-pattern convention (ADR-014)
- MAR-004: File system scanner
- MAR-005: File change detection / incremental rescans
- MAR-006: Metadata provider interface (pluggable agents)
- MAR-007: TMDb integration
- MAR-008: TVDb integration
- MAR-009: MusicBrainz integration
- MAR-010: NFO file import/export
- MAR-011: Local metadata cache layer (upsert + optional find)
- MAR-012: Manual metadata override/editing (apply_override, clear_override, effective_metadata)
- MAR-013: API scaffolding (Axum, health, OpenAPI)
- MAR-014: Library browsing endpoints (list, detail, paginated items)
- MAR-015: Search endpoints (title substring search)
- MAR-016: Collections and playlists
- MAR-017: TV show/season data model
- MAR-018: Music artist/album data model
- MAR-019: Genre taxonomy data model
- MAR-020: Cast & crew data model
- MAR-021: Probed technical/stream metadata (ffprobe)
- MAR-022: Favorites / watchlist
- MAR-023: Content rating field
- MAR-024: Metadata enrichment pipeline
- MAR-025: Playback resume state
- MAR-026: Smart playlists (rules + read-time evaluation + full CRUD and evaluation endpoints)
- MAR-027: Direct play streaming
- MAR-028: Software transcoding (ffmpeg)
- MAR-029: Hardware transcoding (NVENC)
- MAR-030: Subtitle tracks (discovery, on-demand extraction, WebVTT conversion, serving)
- MAR-031: HLS adaptive-bitrate streaming (fixed 1080p/720p/480p ladder, TTL-based segment cleanup)
- MAR-032: Auth (session-based, first-run admin registration, Argon2id password hashing)
- MAR-033: Multi-user (two-role model, admin-invite, per-user library access, default-deny)
- MAR-034: Parental controls (per-user max content rating, query-layer enforcement on browse/search/smart-playlists, PIN-gated session override)
- MAR-035: Remote access (TLS, forwarded headers, trusted proxies, reverse proxy docs)
- MAR-036: Guest sharing (admin-issued time-limited share tokens scoped to one library or one item; guest browse/stream via token-scoped endpoints; revocation independent of expiry)
- MAR-037: Metadata provider gateway
- MAR-038: Public API documentation for third-party clients
- MAR-039: Docker packaging
- MAR-040: Single-binary build pipeline
- MAR-042: Contribution guidelines + open source licensing setup
- MAR-044: Trickplay scrubbing thumbnails
- MAR-046: Offline downloads / mobile sync
- MAR-048: Webhooks / activity feed (SSE bridge + webhook dispatch + activity feed)
- MAR-074: Web UI pipeline + scaffold (pipeline-first scope; feature pages deferred — see task section)
- MAR-101: First run to first content — library on-ramp (mixed scope; ADR-065). Backend: library CRUD + path/scan-status columns + detect-folders probe, scan orchestrator with SSE progress events (scan.started/walk_progress/probe.batch_progress/enrichment.progress/scan.completed), scan/cancel endpoints, first-boot config-libraries import, per-library `?sort=added`. Frontend: setup wizard steps 2–3 real (folders → create → scan, ticker deleted), admin libraries card grid + form (path lock, detect-folders helper, delete confirm), role-aware home empty state. Docs synced: architecture.md (ERD/scanner/errors/gaps), api-getting-started.md walkthrough, README, mariner.toml.example, ADR-065; plan archived under docs/plans/archive/
- Scan pipeline status — server authority (mixed scope, L1-778): fixed the two admin-card scan bugs + the failure-replay loop. Backend: `libraries` gains persisted `enrichment_status`/`probe_status` + final item-only counters (written at enqueue/completion via the WriteActor); `PipelineStatus` model with sqlx glue; boot reconciliation via `LibraryService::reset_crash_leftover_pipeline_statuses`; `pending_shows`/`run_active` pool accounting with single-winner `maybe_finalize` from all four completion paths (incl. both panic arms); `enqueue_show` routed through `enqueue`; re-scan rejected with 409 (`ScanOrchestratorError::Busy` incl. counter-derived trickplay `active()`); change-aware enrichment enqueue (`find_enrichable_by_library_id_since` + split show-season bound) killing the 30/30 failure replay; symmetric enrichment enqueue log. Frontend: `useScanProgress` is a pure in-memory ticker (localStorage dropped from the admin path; final-event invalidation), API-first admin cards (3s refetch while running, additive pool lines, `strings.scan.enriching`), `AdminScanPage` busy disable + 409 message. OpenAPI/client regenerated (ADR-031). Docs synced: architecture.md (ERD + schema bullets + scanner section). verify.sh --all green. Plan: `docs/plans/scan-pipeline-status.md` (Step 10 — persisted trickplay status — deferred by design).
