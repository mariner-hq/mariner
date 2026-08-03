# Task Queue

## Active

## Backlog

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

---
 
## Phase 1 — Pure backend (no UI surface)
 
- MAR-039: Public API documentation for third-party clients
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
- MAR-053: Transcode-reason transparency (why this file is transcoding)
- MAR-054: Live TV / DVR (tuner + EPG) — flagged v2, not v1
- MAR-057: QR-code device pairing
- MAR-062: Per-profile automatic subtitle language memory
- MAR-063: Smart unconfigured home screen ordering
- MAR-069: "On this day" home-video resurfacing
- MAR-071: Expiring-content calendar view
- MAR-072: One-tap "send to TV" handoff
- MAR-075: Household activity presence (opt-in "who's watching where")
- MAR-076: Auto-generated pre-resume recap (metadata-sourced, non-AI, spoiler-safe)
- MAR-077: Smart duplicate-file detection with merge prompts
- MAR-078: Import wizard from Plex/Jellyfin/Emby
- MAR-079: Idle/energy shutdown scheduling for home server hardware
- MAR-081: "Add via URL/barcode" media request
- MAR-082: Accessibility audio-description track support
- MAR-083: Local network auto-discovery for mobile app
- MAR-084: Simple parental screen-time limits (separate from content rating)
- MAR-088: Per-library scan schedule (nightly/weekly, not just manual/on-demand)
- MAR-089: Bulk metadata edit (apply a genre/rating/collection fix across many selected items at once)
- MAR-090: Watch-time stats per user (simple "you watched X hours this month" summary)
- MAR-094: Chapter marker browsing/jump-to-chapter UI (backend marker support)
- MAR-095: Configurable default subtitle/audio track rules
- MAR-096: Storage location move/migrate helper
- MAR-098: Simple bandwidth cap setting for remote streams
## Phase 2 — Scaffolding UIs (baseline UI shell/framework needed before anything else can build on it)
 
- MAR-038: Web UI
- MAR-040: Chromecast casting support
## Phase 3 — Mixed backend + frontend (meaningful work on both sides in the same task)
 
- MAR-052: Metadata match confidence UI (surfacing needs_review)
- MAR-055: One-click setup wizard with auto-detected folders
- MAR-056: Plain-language error messages
- MAR-058: "Request something" inbox for non-admin users
- MAR-059: Automatic "what's new" weekly digest
- MAR-060: Kid-safe simplified home screen mode
- MAR-061: Zero-setup guest share landing page
- MAR-064: Gesture-based mobile remote control
- MAR-065: Plain-English storage/health dashboard
- MAR-066: Auto-generated movie night shuffle ("surprise me" queue)
- MAR-067: Photo-based cast recognition browsing
- MAR-068: One-tap "fix this" metadata re-match button
- MAR-070: Multi-language UI with auto device-locale detection
- MAR-073: Grandparent mode (large-text, high-contrast, minimal UI)
- MAR-074: Plain-language backup/restore wizard
- MAR-080: Family profile avatars with PIN-free quick-switch
- MAR-085: Guided first-scan progress with plain-language stages
- MAR-086: One-button "share my server" invite flow
- MAR-091: Read-only public library page
- MAR-093: Media file health check (flags surfaced in UI)
- MAR-097: Client device management screen
- MAR-099: First-run guided tour / onboarding checklist
## Phase 4 — Fully frontend (polish on top of already-existing backend capability)
 
- MAR-087: Plain-language roadmap/changelog screen
- MAR-092: Custom home screen row builder
 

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
