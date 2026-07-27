# Task Queue

## Active

**Nothing**

## Backlog


 
### MAR-011: Local metadata cache layer — pending
 
**Context**
 
MAR-006–010 built four metadata sources that all produce the shared
`ProviderMetadata` type, but nothing persists a fetched result yet. This
task is the glue: given a `media_item` and a fetched `ProviderMetadata`,
store it in `media_metadata` (MAR-003's schema) so repeat lookups don't
re-hit the network — and so the effective-metadata merge MAR-012 builds
has something real to read from.
 
**Description**
 
1. Add repository functions to `crates/core/src/models/media_metadata.rs`
   (per ADR-014 — no queries live outside this file): an upsert function
   that takes a `media_item_id` and a `ProviderMetadata`, and either
   inserts a new row or replaces the existing provider-sourced row for
   that item.
2. **The database *is* the cache.** No separate in-memory or external
   cache layer (no LRU, no Redis) for v1 — `media_metadata` already
   serves this purpose; a caller checks for an existing row before
   deciding whether to hit a provider at all.
3. This task implements the storage mechanism only — it does not decide
   *when* a media_item gets matched to a specific provider result (initial
   match vs. a user-triggered re-match). That's a caller's decision, for
   a future task once an API/UI exists to drive it.
**Design decisions**
 
- **Upserting provider-sourced metadata must never touch
  `metadata_overrides`.** This is the same guarantee MAR-003 tested for
  — a fresh fetch (even one replacing a previous provider's data
  entirely) only ever writes to `media_metadata`. A test proving this
  (fetch → override → re-fetch → override still intact) is mandatory,
  not optional.
- No automatic staleness/refresh logic in this task — explicit re-fetch
  only. Time-based cache invalidation is a real feature but not this
  task's scope.
**Out of scope**
 
- Deciding which provider to query or when — no caller exists yet
- Any API endpoint exposing this — MAR-013/014
- Cache invalidation/expiry policy
**Acceptance criteria**
 
- [ ] `cargo build --workspace`, `clippy -D warnings`, `fmt -- --check` pass
- [ ] Named tests (ADR-013): upsert-creates-new-row, upsert-replaces-
      existing-provider-row, upsert-does-not-touch-existing-overrides
      (the critical one), find-by-media-item-id-returns-none-when-absent
- [ ] All queries live in `models/media_metadata.rs` per ADR-014
- [ ] `.agent/context.md` updated
**Key constraints from existing ADRs**
 
- ADR-011: no destructive overwrite of override data — see design decision above
- ADR-014: repository pattern, no raw queries outside the model file
- ADR-013: test list above is mandatory absent explicit permission to drop one
**Dependencies**
 
- MAR-003 (`media_metadata`/`metadata_overrides` schema)
- MAR-006 (`ProviderMetadata` shared type)
---
 
### MAR-012: Manual metadata override/editing — pending
 
**Context**
 
MAR-003 designed the `metadata_overrides` schema; MAR-011 gives it real
provider data to sit alongside. This task builds the actual logic: apply
a manual edit to one field, read the *effective* metadata for an item
(provider values with overrides layered on top, per field), and revert a
single field back to its provider value.
 
**Description**
 
1. Repository functions in `models/metadata_overrides.rs` (per ADR-014):
   `apply_override(media_item_id, field_name, value)`,
   `clear_override(media_item_id, field_name)`, and an `effective_metadata`
   read function that merges a `media_metadata` row with any active
   overrides for that item, field by field.
2. **Validate `field_name` against a fixed, known set** (title, year,
   overview, runtime, poster_url) rather than accepting an arbitrary
   string — an unvalidated field name creates an override row nothing
   ever reads, silently. Reject anything else with a named error.
**Out of scope**
 
- Any API endpoint — a future task
- Bulk/multi-field override in one call — one field per call is enough for v1
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: apply-override-changes-effective-value,
      clear-override-reverts-to-provider-value, effective-metadata-with-
      no-overrides-equals-provider-data, invalid-field-name-is-rejected
- [ ] `.agent/context.md` updated with the supported field set
**Key constraints from existing ADRs**
 
- ADR-014: repository pattern
- ADR-013: tests mandatory
**Dependencies**
 
- MAR-011 (provider-sourced data this layers on top of)
---
 
### MAR-013: REST API scaffolding + OpenAPI spec — pending
 
**Context**
 
`crates/api` has been a stub since MAR-001. This task wires it into
`mariner`'s `main.rs` for real — the first task where Axum actually
serves a request.
 
**Description**
 
1. Axum router scaffolding in `crates/api`, mounted from `mariner`'s
   `main.rs`, bound to `Config.server` (MAR-002).
2. A `/health` endpoint as the first real route — proves the wiring end
   to end.
3. OpenAPI spec generation via `utoipa` (or confirm the current
   recommended Axum-integrated OpenAPI crate against its own docs rather
   than assuming — don't default to a name from memory without checking
   it's still current). Spec generated from route annotations, not
   hand-maintained separately.
4. Centralized error-handling middleware mapping internal error types
   (`ModelError`, `ProviderError`, `ScanError`, `ConfigError`) to proper
   HTTP status codes and a consistent JSON error body shape — not each
   handler inventing its own error response.
5. Request tracing/logging middleware, and CORS configuration (needed
   once MAR-030+'s web UI runs as a separate origin in dev).
6. All routes under a versioned prefix (`/api/v1/...`).
**Design decisions**
 
- **Any handler that does blocking work must wrap it in
  `tokio::task::spawn_blocking`.** This is the first task where the
  scanner's still-open blocking-fs-in-async issue (flagged repeatedly in
  review) actually matters: a blocking call inside a handler stalls that
  worker thread for *every* concurrent request, not just other scans.
  State this as a standing rule for every task from here on, not just a
  one-time fix.
**Out of scope**
 
- Business-logic endpoints — MAR-014/015
- Auth middleware — MAR-025
- Rate limiting
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] `/health` returns 200 with a real response body
- [ ] OpenAPI spec is generated and reachable (e.g. `/api/v1/openapi.json`)
- [ ] Named tests: each mapped error type produces the correct HTTP
      status and body shape; a deliberately-blocking test handler proves
      concurrent requests aren't stalled by it (this is the test that
      actually verifies the spawn_blocking rule, not just documents it)
- [ ] `.agent/context.md` updated with the router structure and error-
      mapping table
**Key constraints from existing ADRs**
 
- ADR-002: Axum, tokio
- ADR-006: consistent error boundary
- ADR-013: tests mandatory
**Dependencies**
 
- MAR-002 (server bind config)
---
 
### MAR-014: Library browsing endpoints — pending
 
**Context**
 
The first real business-logic endpoints, built on MAR-013's scaffolding
and the repository functions from MAR-003/011/012.
 
**Description**
 
1. `GET /api/v1/libraries` — list configured libraries.
2. `GET /api/v1/libraries/{id}` — single library detail.
3. `GET /api/v1/libraries/{id}/items` — paginated media items in a
   library, each with effective metadata (MAR-012) merged in, not
   requiring a second round-trip per item.
4. `GET /api/v1/items/{id}` — single item detail, same merged shape.
5. Offset+limit pagination with a sane default and max page size — no
   unbounded "return everything" query.
6. Response DTOs distinct from internal domain structs — don't leak
   `models::MediaItem` directly as a wire format; a clean boundary here
   avoids every future schema tweak becoming an API breaking change.
**Out of scope**
 
- Search — MAR-015
- Streaming — MAR-018+
- Mutating endpoints (create/edit library) — a future admin task, not
  yet numbered; flag this as a real gap rather than silently including
  it here
- Auth/permission filtering — MAR-025
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests covering: list libraries, paginate items past a page
      boundary, item response includes merged effective metadata, 404
      on an unknown library/item ID
- [ ] `.agent/context.md` updated with the DTO shapes and pagination
      defaults
**Key constraints from existing ADRs**
 
- ADR-013: tests mandatory
- ADR-014: handlers call repository functions, never raw queries
**Dependencies**
 
- MAR-013 (router, error mapping)
- MAR-012 (effective metadata)
---
 
### MAR-015: Search endpoints — pending
 
**Context**
 
**This is local library search — finding something already in Mariner's
own scanned/cached data — not a live query against TMDb/TVDb/MusicBrainz.**
Stating this explicitly because "search endpoints" is genuinely ambiguous
without it, and the two are very different features.
 
**Description**
 
1. `GET /api/v1/search?q=...&type=...` — matches against effective
   metadata titles (not raw filenames), optionally filtered by media type.
2. **v1 uses simple `LIKE '%query%'` substring matching, not SQLite
   FTS5.** A full-text search virtual table is a real, worthwhile
   upgrade later, but it's meaningful added scope (a virtual table plus
   keeping it in sync with the source table via triggers) — explicitly
   deferred, not silently skipped. Note this in `context.md` as a known
   future improvement.
**Out of scope**
 
- FTS5 / full-text search — future task
- Live external provider search — that's MAR-006-009's existing `search()`
  trait method, already built, unrelated to this endpoint
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: substring match finds expected items, type filter
      narrows results, no-match returns an empty list (not an error —
      an empty search result is not a failure case)
- [ ] `.agent/context.md` updated, noting FTS5 as deferred
**Key constraints from existing ADRs**
 
- ADR-013: tests mandatory
- ADR-014: repository pattern
**Dependencies**
 
- MAR-014 (DTO shapes, router patterns to reuse)
---
 
### MAR-016: Collections and playlists — pending
 
**Context**
 
Not in MAR-003's original schema — this task adds its own additive
migration for `collections` and `collection_items` (a join table between
collections and media items), following the same repository-pattern and
FK-discipline conventions MAR-003 established.
 
**Description**
 
1. New migration: `collections` (name, owner user, created/updated
   timestamps) and `collection_items` (collection_id, media_item_id,
   position/sort order for manual ordering within a collection).
2. Repository functions per ADR-014, same one-file-per-table pattern.
3. Scope is schema + repository layer only, matching how MAR-003 preceded
   MAR-013/014 — no HTTP endpoints in this task.
**Design decisions**
 
- **`collection_items.media_item_id` uses `ON DELETE CASCADE`, not
  `RESTRICT`** — a deliberate, reasoned exception to MAR-003's
  RESTRICT-everywhere default, not a violation of it. Losing one join-
  row when a media item is deleted just shrinks a collection by one
  item; it isn't data loss the way losing a whole `media_item` or
  `library` row would be. `collections.owner_user_id` still uses
  `RESTRICT` — deleting a user shouldn't silently orphan or destroy
  their collections.
**Out of scope**
 
- HTTP endpoints — future task
- Smart/rule-based playlists — MAR-017
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: create a collection, add/reorder/remove items,
      deleting a media item that's in a collection removes just that
      membership row (collection survives), deleting a user with
      collections is rejected (RESTRICT)
- [ ] `.agent/context.md` updated with the schema and the CASCADE-vs-
      RESTRICT rationale above, so it doesn't read as an inconsistency
      to whoever looks at it next
**Key constraints from existing ADRs**
 
- ADR-011: the CASCADE choice here is deliberate and documented, not a
  silent departure from the RESTRICT default
- ADR-014: repository pattern
- ADR-013: tests mandatory
**Dependencies**
 
- MAR-003 (established the FK-discipline convention this extends)
---
 
### MAR-017: Smart playlist logic — pending
 
**Context**
 
Builds on MAR-016. A "smart" playlist's membership is computed at read
time from a stored rule/filter, not stored as static rows. **This task
has a real, honest scope constraint worth stating up front: the current
schema has no `genre` column and no watch-state/resume table (that's
MAR-024, which hasn't happened yet)** — so genre-based and watched-status
rules aren't buildable today. Don't invent columns to work around this;
scope v1 to what the schema actually supports.
 
**Description**
 
1. Add an `is_smart` flag and a rule-definition column (e.g. JSON) to
   `collections` via an additive migration, or a dedicated
   `smart_playlist_rules` table — pick one and document why.
2. A small, fixed v1 rule set, limited to fields that exist today:
   media type, year/year range, title-contains.
3. A query function that evaluates a smart collection's rule against
   `media_items` + effective metadata and returns current membership —
   computed live, not cached as static rows (a smart playlist that
   doesn't reflect new scans isn't smart).
**Out of scope**
 
- Genre-based rules — blocked on a schema addition, not this task
- Watched/unwatched rules — blocked on MAR-024
- Arbitrary boolean rule composition (AND/OR trees) — v1 supports a flat
  set of ANDed conditions only; note richer composition as a future gap
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests per supported rule type, plus one proving a newly
      scanned file that matches a smart playlist's rule shows up without
      any explicit "add to playlist" action
- [ ] `.agent/context.md` updated listing exactly which rule types are
      supported and which are explicitly deferred and why
**Key constraints from existing ADRs**
 
- ADR-014: repository pattern
- ADR-013: tests mandatory
- AGENTS.md anti-fabrication rule: don't invent a genre column or a
  watch-state table to unblock a rule type — flag the gap instead
**Dependencies**
 
- MAR-016 (`collections` schema this extends)
---
 
### MAR-018: Direct play streaming endpoint — pending
 
**Context**
 
The first playback-capable endpoint — the actual "watch something"
feature.
 
**Description**
 
1. `GET /api/v1/items/{id}/stream` — serves the media item's file bytes.
2. **HTTP Range request support is mandatory, not optional.** Without
   206 Partial Content responses, seeking/scrubbing doesn't work and
   browsers' native `<video>` behavior breaks. Check whether
   `tower-http`'s file-serving utilities cover this before hand-rolling
   range handling.
3. File I/O must be async (`tokio::fs`) or explicitly `spawn_blocking`-
   wrapped — never a direct synchronous `std::fs` call inside the async
   handler (per MAR-013's standing rule).
4. **The file path served is always resolved from the DB via the item's
   already-known, already-scanned path — never from anything in the
   request itself.** This is a classic path-traversal attack surface if
   not handled this way; same principle as MAR-010's NFO-export path
   safety rule.
5. Correct `Content-Type` based on the file's actual container/extension.
**Out of scope, but flag explicitly rather than silently skip**
 
- Transcoding — MAR-019/020
- Subtitles
- **Auth-gating the stream URL — MAR-025 hasn't happened yet, so this
  endpoint is genuinely unauthenticated in the interim.** This is a real
  security gap, not a hypothetical one — acceptable for local/trusted-
  network use during development, but should be called out plainly in
  `context.md`, not buried.
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: full-file request succeeds, a Range request returns
      206 with the correct byte range, an out-of-bounds range is
      rejected correctly, a request for an unknown item ID 404s, a
      request can't be tricked into serving a path outside the item's
      own known location (an actual test attempting this, not just a
      code comment asserting it's safe)
- [ ] `.agent/context.md` updated, explicitly noting the unauthenticated-
      until-MAR-025 gap
**Key constraints from existing ADRs**
 
- ADR-013: tests mandatory, including the path-safety test above
- The spawn_blocking rule from MAR-013
**Dependencies**
 
- MAR-014 (item lookup)
- MAR-013 (router, error mapping)
---
 
### MAR-019: Software transcoding fallback (ffmpeg pipeline) — pending
 
**Context**
 
Not every file is directly playable by every client. MAR-018 handles the
happy path; this handles the fallback via a real, live ffmpeg transcode.
 
**Description**
 
1. **ffmpeg is a required external, host-installed binary this task
   shells out to — it is not vendored or bundled.** Worth stating plainly
   as a real tension with the README's "single binary, zero-dependency
   deploy" pitch, not papered over: from this task onward, a working
   Mariner deployment requires ffmpeg on `PATH`. Document this in
   `context.md` and flag it as a product-level fact worth knowing, not
   just an implementation detail.
2. A fixed v1 allow-list of container/codec combinations considered
   safe for direct play; anything outside it triggers a transcode. Keep
   this simple for v1 — a capability-negotiation protocol is future scope.
3. Pipe ffmpeg's stdout directly into the HTTP response as a streaming
   body — never buffer the full transcoded output in memory or on disk
   first.
4. **The ffmpeg command is built with explicit args via `Command::new`,
   never through a shell string** — no `sh -c` with interpolated input,
   to rule out command injection entirely, not just make it unlikely.
5. **The child ffmpeg process must be killed if the client disconnects
   mid-stream.** This is a correctness requirement, not a nice-to-have —
   without it, orphaned ffmpeg processes accumulate indefinitely under
   normal use (every abandoned seek, every closed browser tab).
**Out of scope**
 
- Hardware acceleration — MAR-020
- Subtitle burn-in
- Any per-client capability negotiation beyond the fixed allow-list
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a file outside the direct-play allow-list triggers a
      transcode, transcoded output streams without full buffering
      (verify via a bounded-memory assertion or streaming-body check,
      not just "it returns data"), a simulated client disconnect
      actually terminates the ffmpeg child process (check the process is
      gone, don't just assert the handler returned), a malicious-looking
      file path/name doesn't reach the command line unescaped
- [ ] `.agent/context.md` updated with the allow-list, the ffmpeg
      dependency fact from point 1, and the process-lifecycle handling
**Key constraints from existing ADRs**
 
- ADR-013: tests mandatory, especially the process-cleanup test
- The spawn_blocking / async-I/O rule from MAR-013/018
**Dependencies**
 
- MAR-018 (this is its fallback path)
---
 
### MAR-020: Hardware transcoding integration (first backend) — pending
 
**Context**
 
Extends MAR-019 with one hardware-accelerated encode path — "first
backend" per the task title, matching the earlier roadmap decision to
start with one path rather than all of them. **Recommending NVENC
(NVIDIA) as the default for this first backend**, since it matches the
hardware already available for local testing — stated explicitly as a
recommendation to confirm, not a silent assumption.
 
**Description**
 
1. Extend MAR-019's ffmpeg pipeline with an NVENC-specific argument
   profile (e.g. `h264_nvenc`) as an alternative to the software encoder.
2. **Attempt-and-fallback, not a separate detection subsystem.** Try the
   hardware-accelerated path; if ffmpeg's own output indicates a
   hardware-init failure, retry the same request with the software
   pipeline from MAR-019. No standalone startup capability probe for v1
   — that's more machinery than "first backend" needs.
3. Add a `Config` toggle (per MAR-002's additive pattern) to disable
   hardware transcoding entirely — not every deployment has a GPU, and
   this shouldn't require code changes to turn off.
**Out of scope**
 
- Any second hardware backend (VAAPI, QSV) — explicitly deferred to a
  future task once this one's pattern is proven
- Capability auto-detection at startup
**Acceptance criteria**
 
- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: hardware path is attempted when enabled, a simulated
      hardware-init failure correctly falls back to software transcoding
      without failing the request, the config toggle actually disables
      the hardware path entirely when off
- [ ] `.agent/context.md` updated with the backend choice and rationale,
      the fallback behavior, and the config toggle
**Key constraints from existing ADRs**
 
- ADR-013: tests mandatory, including the fallback test
- Builds directly on MAR-019's process-lifecycle and command-construction
  safety rules — nothing about those changes here
**Dependencies**
 
- MAR-019 (software pipeline this extends)
- MAR-002 (config toggle)


---

- MAR-006-1: Extended metadata fields (genres, cast/crew)
- MAR-021: Subtitle extraction (embedded)
- MAR-022: Subtitle format conversion (WebVTT)
- MAR-023: Adaptive bitrate streaming (HLS)
- MAR-024: Playback session/resume state tracking
- MAR-025: Authentication system
- MAR-026: Multi-user support + per-user libraries
- MAR-027: Parental controls
- MAR-028: Remote access (no vendor relay)
- MAR-029: Guest/public sharing links
- MAR-030: Web UI — library browsing
- MAR-031: Web UI — playback
- MAR-032: Web UI — admin/settings
- MAR-033: Public API documentation for third-party clients
- MAR-034: Chromecast casting support
- MAR-035: Docker packaging
- MAR-036: Single-binary build pipeline
- MAR-037: Donation/support page setup
- MAR-038: Contribution guidelines + open source licensing setup
- MAR-039: Benchmark suite (scan speed, idle RAM) vs Jellyfin

## Done
- MAR-001: Project scaffolding and repo structure
- MAR-010: NFO file import/export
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
