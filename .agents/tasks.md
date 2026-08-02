# Task Queue

## Active

## Backlog

## MAR-030: Subtitle tracks

### Context

Browsers can only play subtitles natively in WebVTT. Media files may
have subtitle tracks embedded in the container or sitting alongside as
sidecar files — in formats like SRT, ASS, or VTT. This task covers the
full pipeline: discovery, on-demand extraction, and WebVTT conversion
for browser playback.

### Description

1. **Embedded track discovery** via ffprobe: enumerate subtitle streams
   in a container (language, codec/format, forced/default flags).
2. **Sidecar file discovery**: co-located `.srt`/`.ass`/`.vtt` files
   matching the media filename (including simple language-suffix
   conventions like `Movie.en.srt`).
3. New `subtitles` table: `media_item_id`, `language`, `format`,
   `source` (embedded vs external), `forced`, `default`, plus a
   reference to the extracted/original file location.
4. **On-demand extraction** of embedded tracks to standalone files via
   ffmpeg — happens on first request, not during scan/enrichment.
5. **On-demand WebVTT conversion** via ffmpeg: SRT→VTT, ASS→VTT.
   Pass-through (no conversion) when the source is already VTT.
6. **Cache** both extracted and converted output — extract once, convert
   once, serve the cached file thereafter.
7. Endpoints: `GET /items/{id}/subtitles` (list available tracks) and
   `GET /items/{id}/subtitles/{track_id}` (serve VTT for HTML5 `<track>`).

### Design decisions — stated explicitly

- **On-demand extraction + conversion, cached after first use** — not
  part of scanning (MAR-004/005) or enrichment (MAR-024). Same reasoning
  as MAR-021's probe being kept out of the scan path: keeps the
  scan-speed benchmark meaningful, and most tracks are never requested.
- **Sidecar language-suffix parsing is best-effort**, not a full BCP-47
  parser — common two/three-letter codes handled, anything unrecognized
  is stored with a `null`/`unknown` language rather than guessed at.
- **ASS styling may be lossy-converted.** Positioning, colors, and
  other ASS-specific styling are not guaranteed to survive conversion
  to plain WebVTT cues — flagged explicitly as a known v1 limitation
  rather than something to silently attempt and hope works.

### Out of scope

- Preserving ASS advanced styling/positioning in the converted output
- Subtitle burn-in (rendering subtitles into the video stream itself)
- Subtitle search/download from external providers (OpenSubtitles etc.)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: embedded-track discovery correctly enumerates
      multiple subtitle streams with language/flags, sidecar discovery
      matches common filename conventions, an unrecognized sidecar
      suffix stores as unknown-language rather than erroring, extraction
      is skipped on second request for an already-extracted track,
      SRT source converts to valid VTT, already-VTT source is served
      without invoking ffmpeg, a converted track is cached and not
      re-converted on a second request, an ASS source with styling
      converts without erroring (content correctness, not styling
      fidelity, is what's asserted)
- [ ] `.agents/context.md` updated with supported sidecar naming
      conventions, the on-demand-extraction decision, and the
      ASS-styling limitation

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-012, ADR-013, ADR-014

### Dependencies

- MAR-021 (ffprobe usage pattern this reuses)

---

## MAR-031: Adaptive bitrate / HLS

### Context

The most complex streaming task: packages transcoded output as HLS
(segmented `.m3u8` + `.ts`/`.m4s` segments) so clients can adapt quality
to available bandwidth, rather than a single fixed-quality continuous
stream.

### Description

1. Segment generation via ffmpeg, producing an `.m3u8` manifest plus
   media segments for each rendition.
2. Multiple quality renditions per source, packaged together as a
   master playlist referencing each variant playlist.
3. Reuses MAR-028/MAR-029's transcode paths (software or hardware) to
   actually produce each rendition's video stream — this task adds the
   segmenting/manifest layer on top, it doesn't reimplement encoding.
4. Segment lifecycle management: cleanup of segments/manifests once a
   playback session ends or times out, to avoid unbounded disk growth
   from abandoned sessions.

### Design decisions — stated explicitly

- **Fixed rendition ladder, not per-client dynamic ladder.** v1 ships a
  small fixed set of quality tiers (e.g. 1080p/720p/480p) generated the
  same way for every session, rather than computing a custom ladder per
  client/source. Consistent with the project's direct-play-first,
  keep-it-simple philosophy — a dynamic ladder is a possible future
  task, not attempted here.
- **Segment TTL / cleanup on session end or idle timeout**, explicitly
  designed rather than left to accumulate — ties into ADR-011's
  human-in-the-loop spirit even though this is disk cleanup, not DB
  deletion: the cleanup policy is a stated design choice, not a
  silent/implicit background job with unclear triggers.

### Out of scope

- Per-client dynamic rendition-ladder computation
- Audio-only or multi-audio-track adaptive streams
- Live/DVR-style streaming (this is on-demand HLS only)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a session produces a valid master playlist
      referencing all fixed-tier variant playlists, segments generate
      correctly for at least two tiers, an idle/ended session's
      segments are cleaned up per the stated TTL policy (verified by
      asserting file removal, not just that a cleanup function was
      called)
- [ ] `.agents/context.md` updated with the fixed rendition ladder
      values and the segment cleanup policy

### Key constraints from existing ADRs

- ADR-002, ADR-006, ADR-011 (cleanup policy stated explicitly), ADR-012,
  ADR-013, ADR-014

### Dependencies

- MAR-028, MAR-029 (rendition encoding)

---

## MAR-032: Auth

### Context

Nothing in the project has required a login yet — everything so far
assumes a single implicit owner. This task introduces real
authentication as the foundation MAR-033 (multi-user) builds on.

### Description

1. `users` table already exists (MAR-003); this task adds password
   storage (hashed, never plaintext) and credential verification.
2. Session-based auth: server-issued session token on successful login,
   stored server-side (SQLite-backed session table), validated per
   request via middleware.
3. First-run setup flow: when no users exist yet, the API allows
   creation of exactly one initial admin account, then closes that
   open-registration path.
4. Login/logout endpoints; session expiry/renewal policy.

### Design decisions — stated explicitly

- **Server-side sessions, not stateless JWT.** Mariner is a self-hosted,
  typically single-instance server — there's no multi-server-cluster
  need that JWT's statelessness would solve, and server-side sessions
  are simpler to revoke/audit. Explicitly the simpler choice over the
  "more scalable" one, because the scale doesn't apply here.
- **Password hashing via a modern algorithm (argon2)** — not a
  bring-your-own-crypto shortcut, and not deferred as "we'll add real
  hashing later."
- **First-run-only open registration.** Exactly one account can be
  created without an existing authenticated admin session; every
  subsequent user creation requires MAR-033's admin-invite flow. This
  closes the obvious "anyone can just create an account" gap on a
  server exposed via MAR-035.

### Out of scope

- OAuth/SSO/external identity providers
- Password reset flows (no email delivery infrastructure exists yet)
- Multi-user account management itself (MAR-033)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: first-run creates exactly one account and then
      rejects further unauthenticated registration attempts, correct
      credentials issue a valid session, incorrect credentials are
      rejected without leaking whether the username exists, an expired
      session is rejected by the auth middleware, passwords are never
      retrievable in plaintext from storage
- [ ] `.agents/context.md` updated with the session-vs-JWT decision and
      the first-run registration behavior

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-003 (users table)

---

## MAR-033: Multi-user

### Context

Builds directly on MAR-032. Introduces real multiple accounts with
distinct roles, replacing the single-implicit-owner assumption that
MAR-025's `playback_state` (and everything since) was built against.

### Description

1. Admin-invite flow for creating additional accounts (closing the
   first-run-only gap from MAR-032).
2. Role distinction: **admin** vs **standard user** — admins can manage
   libraries and other user accounts, standard users cannot.
3. Per-user library access: which libraries a given account can see/
   browse, not just per-user watch state (which already worked per-user
   since MAR-025's schema always had `user_id`).
4. Retrofitting: confirms every table with a `user_id` column
   (`playback_state`, `smart_playlists`) behaves correctly once more
   than one real account exists — this is largely a validation pass on
   already-correct schemas rather than new schema design.

### Design decisions — stated explicitly

- **Two roles only: admin and standard user.** No granular per-permission
  system (e.g. "can manage libraries but not users") in v1 — flagged
  explicitly as a simplification rather than an oversight.
- **Library access is allow-list based per user**, defaulting new
  non-admin accounts to no libraries until an admin grants access,
  rather than defaulting to all-libraries-visible.

### Out of scope

- Granular/custom permission systems beyond the two-role model
- Per-user storage quotas or resource limits

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: an admin can create a standard-user account, a
      standard user cannot create accounts or manage libraries (403,
      not a silent no-op), a new standard user sees zero libraries until
      granted access, MAR-025 playback state and MAR-026 smart
      playlists remain correctly isolated per user once a second real
      account exists
- [ ] `.agents/context.md` updated with the two-role model and the
      default-deny library access decision

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-032 (auth foundation)
- MAR-025, MAR-026 (existing per-user tables being validated)

---

## MAR-034: Parental controls

### Context

Uses the content rating field introduced back in MAR-023, now that
MAR-033 provides real per-user accounts to attach a restriction to.

### Description

1. Per-user maximum-allowed-rating setting (references MAR-023's
   free-text rating field), set by an admin on a standard user's
   account.
2. Enforcement point: restricted content is filtered out of browse,
   search (MAR-015), and smart-playlist (MAR-026) results at the query
   layer — not hidden client-side only.
3. PIN-gated override: a short numeric PIN (separate from the account
   password) that temporarily lifts the restriction for the current
   session, for the "parent wants to let the kid watch one specific
   thing" case.

### Design decisions — stated explicitly

- **Enforced at the API query layer, not the UI.** A restricted item
  never appears in any API response the restricted account is entitled
  to — a determined user hitting the API directly gets the same
  filtering as the UI. This was stated explicitly because a UI-only
  restriction would be trivially bypassable and isn't considered
  acceptable for this feature's purpose.
- **PIN override is session-scoped and temporary**, not a permanent
  setting change — it doesn't alter the user's stored max-rating, it
  bypasses the filter for the remainder of the current session only.

### Out of scope

- Fine-grained content warnings/tags beyond the single rating field
- Time-of-day / schedule-based restrictions

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a restricted-rating item is absent from a restricted
      user's browse results, the same item is absent from that user's
      search and smart-playlist results (confirms query-layer
      enforcement across all three surfaces, not just one), correct
      PIN entry lifts the restriction for the session, an incorrect PIN
      does not lift it, the restriction returns on a new session after
      PIN-override expiry
- [ ] `.agents/context.md` updated with the query-layer enforcement
      decision and PIN-override scoping

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-023 (content rating field)
- MAR-033 (per-user accounts)
- MAR-015, MAR-026 (surfaces requiring filtering)

---

## MAR-035: Remote access

### Context

Makes the server reachable outside the local network. Deliberately
scoped modestly rather than attempting a full built-in relay/tunnel
service.

### Description

1. TLS support for the API/streaming endpoints (certificate
   configuration, not certificate issuance/renewal automation).
2. Documented reverse-proxy configuration patterns (e.g. nginx, Caddy)
   for exposing the server safely — shipped as documentation/example
   config, not as code the server runs itself.
3. Any server-side changes needed to play correctly behind a reverse
   proxy (correct handling of forwarded headers, etc.).

### Design decisions — stated explicitly

- **No built-in relay/tunnel service in v1.** A Plex-Relay- or
  Tailscale-style always-available remote-access feature is explicitly
  out of scope — that's a materially bigger undertaking (NAT traversal,
  relay infrastructure) than a self-hosted single-server project
  currently warrants. v1 remote access means "you point a reverse proxy
  at it," documented well, not "it just works from anywhere with zero
  configuration."
- **TLS termination can happen at the reverse proxy or the server
  itself** — both are supported/documented, neither is mandated.

### Out of scope

- Built-in relay/tunnel/NAT-traversal service
- Automated certificate issuance (e.g. ACME/Let's Encrypt integration)
- Dynamic DNS integration

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: server correctly serves over TLS when configured
      with a certificate, forwarded-header handling correctly resolves
      client IP/scheme when behind a documented reverse-proxy config
      (tested via simulated forwarded headers)
- [ ] `.agents/context.md` updated with the explicit non-goal (no
      built-in relay) and links to the documented reverse-proxy configs
- [ ] Reverse-proxy example configs (nginx, Caddy) committed alongside
      the docs, not just described in prose

### Key constraints from existing ADRs

- ADR-002, ADR-006, ADR-013, ADR-014

### Dependencies

- MAR-032 (auth should exist before exposing the server externally)

---

## MAR-036: Guest sharing

### Context

A lighter-weight sharing mechanism than full multi-user accounts
(MAR-033) — letting an admin share a specific library or item with
someone who doesn't get a real account.

### Description

1. Signed, time-limited share tokens scoped to a specific library or
   individual `media_item`, generated by an admin.
2. Guest access endpoint: a token grants read/stream access to exactly
   what it's scoped to, nothing else — no browsing outside the shared
   scope.
3. Optional expiry on each token; admin can revoke a token before its
   natural expiry.

### Design decisions — stated explicitly

- **Token-scoped access, not a guest "account."** A share token is not
  a lightweight user row — it carries its own scope (library or item)
  and expiry directly, distinct from MAR-033's account model. No
  `playback_state`, `smart_playlists`, or other per-user tables apply
  to guest access.
- **Revocable independent of expiry.** An admin can invalidate a token
  immediately, not just wait for it to expire — required for the
  "oops, shared the wrong thing" case.
- **Scope is exactly one library or one item per token**, not an
  arbitrary multi-item selection — keeps the token model simple; an
  admin wanting to share several things issues several tokens.

### Out of scope

- Guest accounts with persistent state (that's MAR-033's territory)
- Arbitrary multi-item/multi-library scope on a single token
- Guest-initiated actions beyond browse/stream (no favoriting, no
  playlist creation, etc.)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: a valid token grants access only to its scoped
      library/item and nothing else, an expired token is rejected, a
      revoked-but-not-yet-expired token is rejected immediately after
      revocation, a token scoped to a single item cannot be used to
      browse the containing library
- [ ] `.agents/context.md` updated with the token scope model and the
      revocation-vs-expiry distinction

### Key constraints from existing ADRs

- ADR-003, ADR-006, ADR-011, ADR-013, ADR-014

### Dependencies

- MAR-033 (admin role, to gate who can issue tokens)

---

## MAR-037: Metadata provider gateway

### Context

MAR-024 hardcoded provider precedence into
`EnrichmentService::search_and_fetch` (Movie=TMDb, TV=TVDb→TMDb fallback on
NotFound only, Music=MusicBrainz). The provider research
(`docs/metadata-provider.md`, Decisions 2026-08-01 — approved by the
maintainer) concluded that every future provider takes one of three shapes
(match / field-enricher / artwork), that keyless providers should ship by
default for a Jellyfin-like "just works" experience, and that bundled/shared
API keys are rejected on legal grounds. This task replaces the hardcoded
precedence with a configurable, per-library-type gateway and ships the first
keyless providers.

### Description

1. **Gateway replaces hardcoded precedence.** Add a configurable ordered
   provider list per library type; enrichment walks the list until a match
   provider succeeds, then runs field-enrichers and (future) artwork
   fetchers. Defaults reproduce MAR-024's behavior exactly, so existing
   installs see no regression.
2. **Three provider kinds, never one flat queue** (research doc §1):
   - **Match providers** (`search` → id → `fetch_details`): first successful
     match wins; fall through to the next provider on `NotFound`/empty only
     — never on `ProviderFailure`/`RateLimited` (preserve MAR-024's tested
     semantics).
   - **Field-enrichers** (given a matched item, add fields like overview,
     ratings, tags): always run, merge — must not clobber match-provider
     fields. Likely a sibling trait to `MetadataProvider`, whose
     search/fetch shape does not fit this concept.
   - **Artwork fetchers** (images for a known item): separate future path.
     Design the seam now; do not force into `MetadataProvider`.
3. **Config.** Per-library-type provider order and optional per-provider
   user keys, through the existing layering (env var → file → default).
   Follow the `AGENTS.md` config-field checklist (TOML placement,
   `MARINER_ENV_VARS`, `test_example_toml_structure`, `mariner.toml.example`
   sync).
4. **First keyless providers** (research doc §2, recommendation matrix):
   - **iTunes Search API** — music (album/artist/track + artwork); no key,
     no registration, no documented rate limit.
   - **Wikipedia / Wikidata** — multilingual overview fallback for titles
     TMDb/TVDb miss (e.g. Arabic libraries); no key; mandatory descriptive
     User-Agent; WDQS 60 s query deadline / max 5 parallel queries per IP.
5. **Rate-limit pacing per provider.** Extend the MusicBrainz `pace_request`
   pattern (1 req/s hard) to TMDb (~40 req/s soft ceiling) and TVDb, and add
   pacing per each new provider's verified limits (see `docs/benchmarks.md`
   note: the recorded live run exceeded TMDb's ceiling).
6. **Docs sync** (ADR-012): `docs/architecture.md` (precedence paragraph
   replaced by the gateway), `docs/metadata-provider.md` (mark shipped
   providers), `.agents/context.md`, and `docs/benchmarks.md` if the bench
   wiring changes.

### Design decisions — stated explicitly

- **Per-library-type order is config, not code.** Default order matches
  MAR-024 today (Movie=[tmdb], TV=[tvdb, tmdb], Music=[musicbrainz, itunes]);
  users can reorder or add providers without a code change.
- **Fall-through on `NotFound`/empty only.** `ProviderFailure`/
  `RateLimited` abort the item (recorded as failed), never silently try the
  next provider — prevents double-counting transient failures as "misses"
  and preserves the tested MAR-024 behavior.
- **Field-enrichers merge, they don't replace.** A Wikipedia overview fills
  `overview` only when the match provider returned none; it never overwrites
  title/year/cast/crew from the match provider.
- **Keyless-first, no bundled keys** (research doc §3–§4). Keys are
  per-developer by contract; one shared key is a shared rate-limit pool and
  a single point of failure. TMDb bundled-fallback is explicitly out of
  scope pending legal review.
- **Artwork fetchers get their own seam now** — fitting them into
  `MetadataProvider` would break ADR-005's trait shape (research doc,
  Artwork section).
- **Pacing lives in the provider, serialization in the queue** — same split
  as MAR-024: providers pace their own requests; `EnrichmentQueue` keeps the
  global concurrency cap.

### Out of scope

- Bundled/shared keys of any kind, including TMDb bundled-fallback (needs
  legal review first — research doc §4)
- Implementing artwork fetchers — only the trait/path separation
- New library types (anime, books, games) and their providers
- Interactive match-disambiguation UI (deferred by MAR-024)
- Re-enrichment scheduling / auto-trigger (still a distinct future task)

### Acceptance criteria

- [ ] Standard build/lint/fmt gate passes
- [ ] Named tests: per-library-type precedence follows the configured order
      (a custom order is respected), fall-through happens on `NotFound`/
      empty only — not on `ProviderFailure`/`RateLimited` (MAR-024's test
      preserved), a field-enricher adds `overview` without clobbering
      match-provider fields, user-key override precedence (env > file >
      default), iTunes search/fetch happy path via wiremock, Wikipedia
      overview fallback fills a gap TMDb leaves empty, each new provider's
      pacing is respected (concurrency test pattern from MAR-009's fix)
- [ ] Config: `test_example_toml_structure` covers the new fields;
      `MARINER_ENV_VARS` includes every new env var; `mariner.toml.example`
      reflects every field (AGENTS.md config-field checklist)
- [ ] Existing installs without the new config keys behave exactly as before
      (gateway falls back to MAR-024 defaults)
- [ ] `.agents/context.md` updated; `docs/architecture.md` precedence
      paragraph replaced by the gateway; `docs/metadata-provider.md`
      recommendation matrix updated to "shipped"

### Key constraints from existing ADRs

- ADR-005 (pluggable provider trait — gateway must stay additive; propose an
  ADR amendment codifying the three-kind split)
- ADR-006, ADR-013, ADR-014, ADR-016
- ADR-012 (doc sync — each config/architecture change above has a doc
  checklist item)

### Dependencies

- MAR-024 (enrichment pipeline + the precedence semantics being replaced)
- MAR-002 (config layering: env var → file → default)
- `docs/metadata-provider.md` (verified provider facts, limits, doc URLs)
- MAR-007/008/009 wiremock test pattern for provider tests

---

- MAR-038: Web UI
- MAR-039: Public API documentation for third-party clients
- MAR-040: Chromecast casting support
- MAR-041: Docker packaging
- MAR-042: Single-binary build pipeline
- MAR-043: Donation/support page setup
- MAR-044: Contribution guidelines + open source licensing setup
- MAR-045: Benchmark suite (scan speed, idle RAM) vs Jellyfin
- MAR-046: Trickplay scrubbing thumbnails
- MAR-047: Skip intro/credits (chapter/marker-based)
- MAR-048: Offline downloads / mobile sync
- MAR-049: Cross-server watch-state sync
- MAR-050: Webhooks / activity feed
- MAR-051: Server-authoritative party mode (shared playback sessions, with watch-together ready-check start gate)
- MAR-052: Metadata match confidence UI (surfacing needs_review)
- MAR-053: Transcode-reason transparency (why this file is transcoding)
- MAR-054: Live TV / DVR (tuner + EPG) — flagged v2, not v1
- MAR-055: One-click setup wizard with auto-detected folders
- MAR-056: Plain-language error messages
- MAR-057: QR-code device pairing
- MAR-058: "Request something" inbox for non-admin users
- MAR-059: Automatic "what's new" weekly digest
- MAR-060: Kid-safe simplified home screen mode
- MAR-061: Zero-setup guest share landing page
- MAR-062: Per-profile automatic subtitle language memory
- MAR-063: Smart unconfigured home screen ordering
- MAR-064: Gesture-based mobile remote control
- MAR-065: Plain-English storage/health dashboard
- MAR-066: Auto-generated movie night shuffle ("surprise me" queue)
- MAR-067: Photo-based cast recognition browsing
- MAR-068: One-tap "fix this" metadata re-match button
- MAR-069: "On this day" home-video resurfacing
- MAR-070: Multi-language UI with auto device-locale detection
- MAR-071: Expiring-content calendar view
- MAR-072: One-tap "send to TV" handoff
- MAR-073: Grandparent mode (large-text, high-contrast, minimal UI)
- MAR-074: Plain-language backup/restore wizard
- MAR-075: Household activity presence (opt-in "who's watching where")
- MAR-076: Auto-generated pre-resume recap (metadata-sourced, non-AI, spoiler-safe)
- MAR-077: Smart duplicate-file detection with merge prompts
- MAR-078: Import wizard from Plex/Jellyfin/Emby
- MAR-079: Idle/energy shutdown scheduling for home server hardware
- MAR-080: Family profile avatars with PIN-free quick-switch
- MAR-081: "Add via URL/barcode" media request
- MAR-082: Accessibility audio-description track support
- MAR-083: Local network auto-discovery for mobile app
- MAR-084: Simple parental screen-time limits (separate from content rating)
- MAR-085: Guided first-scan progress with plain-language stages
- MAR-086: One-button "share my server" invite flow
- MAR-087: Plain-language roadmap/changelog screen
- MAR-088: Per-library scan schedule (nightly/weekly, not just manual/on-demand)
- MAR-089: Bulk metadata edit (apply a genre/rating/collection fix across many selected items at once)
- MAR-090: Watch-time stats per user (simple "you watched X hours this month" summary)
- MAR-091: Read-only public library page (share a browsable, non-playable catalog view with someone who has no account)
- MAR-092: Custom home screen row builder (user arranges/pins their own rows — "My Anime," "Kids' Shows")
- MAR-093: Media file health check (flags corrupt/truncated/unplayable files proactively, before a user hits it mid-stream)
- MAR-094: Chapter marker browsing/jump-to-chapter UI (for content that already has embedded chapters)
- MAR-095: Configurable default subtitle/audio track rules (e.g. "always default to English audio, off subtitles" per user, applied automatically on every play)
- MAR-096: Storage location move/migrate helper (safely re-point a library when files move drives/paths without losing watch history or metadata)
- MAR-097: Client device management screen (see and revoke active sessions/devices per user, plain-language "this device hasn't been used in 60 days")
- MAR-098: Simple bandwidth cap setting for remote streams (cap max stream quality for outside-network playback to protect home upload bandwidth)
- MAR-099: First-run guided tour / onboarding checklist (walks a brand-new admin through add library → invite users → done, with progress checkmarks)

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
