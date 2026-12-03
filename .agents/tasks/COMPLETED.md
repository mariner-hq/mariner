# Mariner Completed

> Shipped work, regrouped into ROADMAP.md's five lanes for continuity.
> Same MAR-IDs as the original Done list — no renumbering, just resorted.


## Lane 1 — Table Stakes
- MAR-161 — Downloads overhaul: original-file passthrough (Range + attachment, no cache) and queued prepared copies on the MAR-160 queue — up-front `downloads` row with rendition + provenance, `ffmpeg -progress` numeric progress, per-user/global/free-space admission with a reservation ledger, completion-time size re-check, TTL from `ready_at`, encoder-probed H.264/HEVC/AV1 options, dedupe/reuse per rendition, cancel/retry, and a Downloads page with Save/progress/waiting states. ADR-088's first consumer.
- MAR-160 — On-demand job queue engine (ADR-088) and its pool migration: persisted `jobs` + `job_runs` (verdict-`attempts` vs `interruptions`, active-scoped dedupe, numeric progress, waiting reason, cancel flag), the shared job catalog with a run origin + progress/cancel capabilities, an event-driven `QueueService` (zero DB work when idle, per-kind/global concurrency, politeness with grace, timeouts, retries, panic containment, boot reconciliation, Ctrl-C/SIGTERM drain), and the admin `/admin/jobs` API + `/admin/queue` panel. Follow-up: `trickplay`, `marker_analysis` and `probe` joined the catalog (per-kind policies, item-aware politeness via `WATCHED_PRIORITY`, boot recovery) and `TrickplayWorkerPool`/`MarkerWorkerPool`/`ProbeWorkerPool` were deleted; probe keeps the highest background priority and `[jobs] max_concurrent` defaults to 8.
- MAR-067 — Generic background-job scheduler (ADR-079): `scheduled_tasks`/`task_runs`, `SchedulerService` + executor registry, one 60s tick replacing the ad-hoc loops, scan scheduling migrated off `scan_schedules`, admin CRUD + Scheduled tasks page
- MAR-089 — Grandparent mode (ADR-078): declarative shell variants — tile nav, large targets, forced easy reading via `data-persona`. Superseded by MAR-149 (declarative themes), which replaces the persona shell with a built-in theme pack.
- MAR-069 — Watch-time stats (per-user + admin): lifetime totals, completion rate, in-progress, per-library breakdown, top titles + monthly chart on `/users/{id}/stats`; self-service `/me/stats`/`ActivityCard`
- MAR-001 — Project scaffolding and repo structure
- MAR-002 — Core configuration system
- MAR-003 / MAR-003-1 — SQLite schema design + repository-pattern convention (ADR-014)
- MAR-004 — File system scanner
- MAR-005 — File change detection / incremental rescans
- MAR-006 — Metadata provider interface
- MAR-007 / MAR-008 / MAR-009 — TMDb / TVDb / MusicBrainz integrations
- MAR-010 — NFO file import/export
- MAR-011 — Local metadata cache layer
- MAR-012 — Manual metadata override/editing
- MAR-014 / MAR-015 — Library browsing + search endpoints
- MAR-016 — Collections and playlists
- MAR-017 / MAR-018 — TV show + music data models
- MAR-019 — Genre taxonomy
- MAR-020 — Cast & crew data model
- MAR-021 — Probed technical/stream metadata (ffprobe)
- MAR-022 — Favorites / watchlist
- MAR-023 — Content rating
- MAR-024 — Metadata enrichment pipeline
- MAR-025 — Playback resume state
- MAR-026 — Smart playlists
- MAR-027 / MAR-028 / MAR-029 — Direct play / software / hardware (NVENC) transcoding
- MAR-030 — Subtitle tracks
- MAR-139 — Pre-extract + convert embedded subtitles: unified the embedded/sidecar/downloaded subtitle data into one `subtitles` table (probe writes embedded rows, `media_subtitle_tracks` dropped), native SRT/ASS→WebVTT conversion via the new `mariner-subtitles` leaf crate, one-pass embedded extraction, background pre-extraction warming (kills the 21–28 s first-serve latency), SDH/title flags, provider download surface (OpenSubtitles), and an item-detail subtitle picker modal with search/preview/download + fps perfect-match
- MAR-031 — HLS adaptive-bitrate streaming
- MAR-044 — Trickplay scrubbing thumbnails
- MAR-045 — Skip intro/credits
- MAR-046 — Offline downloads / mobile sync: source-aware quality ladder (shared with the HLS `RenditionTier` ladder), optional subtitle burn-in from the item's existing tracks, and item titles/quality/expiry in the downloads API + manager UI. (The MAR-046 sidecar-`.vtt` follow-up is superseded by burn-in.) The download path's UX overhaul — adaptive original-file passthrough + moving the transcode onto an async job queue — is split out to MAR-161.
- MAR-119 — mkv→fMP4 remux
- MAR-129 — AV1 playback verified on NAS
- MAR-155 — User profiles, personas & preferences (ADR-072): 1:1 account↔profile, profile-owned content ceiling + avatar + preference registry, the self-service `me` tag, `/profile` page, player preference wiring, and the persona `kind` declaration (rendering first shipped as ADR-078 shells and is now being delivered by MAR-149 theme packs); feature doc `docs/features/user-profiles.md`
- MAR-154 — Home "up next" rail (next episode per show, after the furthest finished one)
- MAR-140 — Post-play finish behaviour: `playback.on_finish` profile preference (`stay`/`home`/`details`) applied when playback ends with no next episode (movie or last episode); the existing TV next-episode card/autoplay path is unchanged
- MAR-070 — Chapter browsing: embedded chapter titles persisted (`media_markers.title`) and surfaced in a player Chapters tab with timing, numbered fallback, active highlight, and jump-to-chapter; skip intro/credits untouched
- MAR-128 — HLS codec selection (HEVC/AV1): code complete — `LadderEncoder` codec×mechanism matrix, per-codec startup probe, H.264 fail-closed, and the VCN-2/AV1 dav1d fallback chain (`resolve_session_encoder`/`session_fallbacks`, unit-tested). Closed: the Edge/Safari browser-matrix verification and the doc-cell sync were absorbed into the pre-release environment gate (MAR-157).
- MAR-145 — Streaming NAS re-verify: the three code fixes landed + unit-tested (ac3 5.1 PCE reorder, AV1 dav1d fallback chain, keyframe-less AV1 trickplay). Closed: the live NAS/browser re-verification of those plus Firefox remux engagement, the remux seek-disable contract, and the MI Rogue Nation recurrence were absorbed into MAR-157.
- MAR-090 — Backup/restore: full-DB file snapshot via rusqlite's online-backup API, stored under `database.backups_dir`, with admin create/list/download (ranged)/restore/delete. Restore is a marker file applied at boot *before* the pool opens (so forward migrations run on the restored DB) with a `restart_required` response and an in-page restart banner. Round-trip tested. Depth work (version/downgrade guard, partial backups, retention/scheduling, upload-restore, persistent indicator) deferred to MAR-165.
- MAR-060 — Duplicate review: identity-first detection (same `(provider, provider_id)`, then `(size, duration_seconds)` for unenriched rows) surfaced at `GET /admin/duplicates`, and a persisted `duplicate_resolutions` layer with one Resolve action — acknowledge or remove selected members (DB rows + caches only, files untouched) — plus a subtle undo list. Detection/removal service `ops/duplicates.rs`; ADR-084.
- MAR-077 — One-click setup wizard, auto-detected folders: the first-run wizard (welcome → detected folders → create → scan → home), the `detect-folders` probe (bounded depth/file cap, 5-min cache, type guess, scoped-path variant), library creation per folder with inline error/retry, and the aggregated SSE scan step. Verified end-to-end (web + core + API tests green); pre-0.1.0 journey polish tracked as MAR-166.
- MAR-097 — First-run guided tour (ADR-076): replaced the static, per-device localStorage modal with a self-contained mock-UI walkthrough, and moved completion to an account-scoped hidden profile preference (`onboarding.tour_completed`). Skipping/finishing/Escape/arrow keys, restart-on-replay, an empty-library-capable flow, and a top-bar help/replay control; hook/component/HomePage/AppShell tests.
- MAR-149 — Theming engine: declarative token/layout packages; Kid and Grandparent modes become built-in theme packs (UI only).

## Lane 2 — Trust & Transparency
- MAR-013 — API scaffolding (Axum, health, OpenAPI)
- MAR-038 — Public API documentation for third-party clients
- MAR-042 — Contribution guidelines + open source licensing
- MAR-122 — Technical-info depth (profile/pix_fmt/color/channels shown, not hidden)
- MAR-121 — Drop file page cache on probe/trickplay/scan teardown (the memory floor)
- MAR-126 — Steady-state memory audit + NAS measurement
- MAR-050 — Transcode-reason transparency: client-derived `PlaybackReason` explaining each item's direct/remux/HLS decision, a "Why?" disclosure in the quality tab, and a playback-mode badge with tooltip on item detail (web-only; no server decision needed)
- MAR-076 — Metadata visibility + match-confidence: items with no usable metadata (no row, or a bare fallback with an empty title) are hidden from every user-facing listing (browse engine, search, home rails, favorites); shows stay visible when they carry metadata even if some episodes are missing. Ambiguous matches surface a "best-effort match, pending review" badge on the item/show/season detail heroes. ADR-083.
- MAR-144 — HLS seek audio loss: could not be reproduced after the streaming lifecycle work; treated as fixed (2026-12-03). Reopen if it recurs.

## Lane 3 — Together
- MAR-032 — Auth (sessions, Argon2id)
- MAR-033 — Multi-user (roles, per-user library access)
- MAR-034 — Parental controls
- MAR-035 — Remote access (TLS, forwarded headers, trusted proxies)
- MAR-036 — Guest sharing (time-limited tokens)
- MAR-082 — Zero-setup guest share landing page: real `client.share` wiring (scope resolution library/item/server with expired/revoked/invalid states), guest adaptive **HLS** playback bound to the share token (no playback state, per-token cap, revocation cuts playback on the next request), plus a direct/remux path driven by cached guest technical-info. Full **TV browse** (show → season → episodes), token-scoped **artwork** routes, **guest subtitles** (list + WebVTT serve), **library search + load-more paging**, and a production-hardened player (preparing spinner, tap-to-play, retry-on-failure, end overlay).
- MAR-093 — One-button "share my server" invite flow: `ShareScope::Server` (one token, every library), server library picker for guests, and an admin one-button invite (7-day token) with a real scannable QR (`qrcode.react`, lazy-loaded).
- MAR-049 — Server-authoritative party mode (in-memory rooms, server-owned timeline, shared HLS session, web lobby + player mode + nav discovery; guests deferred)

## Lane 4 — AI Vision
- Nothing shipped yet — this lane is next, not behind

## Lane 5 — Platform Maturity
- Release supply-chain slice (2026-11-29, Phase 7): CycloneDX SBOMs per release (`scripts/sbom.sh` → `dist/sbom/`, attached to GitHub releases), a trivy CVE gate on the pushed image digest gated to fixable CRITICAL/HIGH with a per-CVE `.trivyignore.yaml` allowlist, cosign **keyless** image signing + SBOM attestation, SHA-256 checksums and keyless blob signatures for release files, gitleaks (full history) + semgrep scans in CI (observe-only for the first cycle), `CHANGELOG.md` wired to the release body with a generated-notes fallback, and **ADR-104** (which amends ADR-029's signing decision; multi-arch stays gated on an arm64 ffmpeg artifact).
- Browse query engine program — W0–W6 (ADR-070, `docs/plans/archive/browse-query-engine.md`): one compound `BrowseQuery` engine behind every listing (`POST /api/v1/browse`), multi-key sort + compound filters + a shared toolbar, the MAR-033 gating fix on genres/people/search-people, unique-per-title credit counts, smart playlists rebuilt as saved browse queries, deterministic genre art, and the command-palette search overlay. Absorbs the advanced-filters half of MAR-114; supersedes MAR-148's builder.
- Browse toolbar bug-fix passes (follow-up to the program): independent playlist rule identity (editing one rule no longer rewrites its same-field twin), one criterion per filter field instead of every operator, one shared toolbar control height, a search palette that closes on a single outside click, a filter popover that stays open while the grid reloads, stored rule summaries that show genre names instead of ids, and readable shareable filter URLs (`field_operator=value` params, no JSON blob, defaults omitted via `stripSearchParams`, string-only router search serialization).
- Browse program production-hardening pass (2026-09-13, working tree): the engine became the only listing path (every legacy per-surface listing repo + `GET /libraries/{id}/movies`/`/shows` deleted, `GET /favorites` reduced to a gated adapter); a cross-account collections IDOR fixed with an ownership guard on all six by-id routes; the dead `collection_items.position` ordering column and its request/service/repo plumbing deleted; favorited/collection/gated reads scoped through the engine; `browseKeys` invalidation restored for collection/scan/favorite mutations; music artist/album metadata scoped to the viewer's granted libraries; people `role`/`recent` scoped to visible credits; guest viewers scoped to the shared library; stringly-typed engine inputs replaced with `SortKey`/`FilterNode` validation.
- Browse query engine ADR + docs sync: `docs/architecture.md` (schema, listing flow, module map), `docs/api-getting-started.md` §3.2b (`POST /browse` request/response, sort-token and operator vocabulary, gating + flat-favorites exception), `README.md` filter/sort vocabulary, ADR-028 tag order, ADR-070 (one engine, deleted legacy paths, gated favorites, deterministic genre art), and **ADR-071** (user-owned resources are private to their owner — the rule behind the smart-playlist and collections ownership guards).
- MAR-037 — Metadata provider gateway
- MAR-039 / MAR-040 — Docker packaging + single-binary build pipeline
- MAR-048 — Webhooks / activity feed
- MAR-123 — HLS session lifecycle
- R5 chaos harness (first slice, 2026-11-29): `crates/mariner-chaos` + `scripts/chaos.sh` — deterministic fault injection for graceful-shutdown child reaping, fake-ffmpeg SIGKILL tombstoning, source unlink mid-remux, stalled-reader isolation, bounded write-burst backpressure, and 20 simultaneous disconnects (pid/fd/task checks). Manual/scheduled only (scenarios `#[ignore]`d, not a PR gate); the full R5 matrix and the remaining FUSE/hardware cases are in `docs/chaos.md`.
- MAR-124 — HLS pause watchdog (SIGSTOP/SIGCONT)
- MAR-125 — HLS full-GPU ladder fixed for 10-bit HEVC (`scale_vaapi` nv12) + non-VAAPI codec gate + AV1 decode-capability probe
- MAR-127 — HLS audio passthrough default flipped off (Chrome-safe; opt-in whitelist)
- MAR-143 — HLS per-request path canonicalize: canonicalized cache base (once, at construction), UUID-gated session-id join, and the `normalize_hls_path` canonicalize + `starts_with` containment guard with `..`-component rejection; symlink-containment regression test added (`crates/api/src/routes/media/hls.rs`). Closed into the pre-release environment gate (MAR-157) for residual coverage.
- MAR-110 — Metadata editor depth: a single admin "Edit metadata" action beside the art picker opens a per-field dialog (title, year, runtime, overview) over the existing `apply_override`/`clear_override` endpoints — provider value as baseline, Customized marker + Clear, save-on-change — with the artwork staying in the separate picker. The art picker's broken stills section (server rejects `kind=still`) was removed.
- MAR-148 — Advanced smart playlists: the builder now exposes the full engine vocabulary (person, company, network, original_language, country, library, mariner_score, provider_score) with a shared person picker; editing an existing playlist reuses the builder (PUT); the live filter sheet reached parity; the builder carries a one-line hint explaining rule-driven updates.
- MAR-054 — Smart unconfigured home ordering: a pure, deterministic cold-start ranker (normalized quality + popularity + recency + library diversity) now orders the featured union, with a per-profile `home.ordering` preference (smart vs newest-first) as the explicit opt-out (ADR-082).
- MAR-114 — Full-text search + advanced filters: ranked SQLite FTS5 (`search_index` over item/show titles+overviews and person names, trigger-synced, `unicode61` + diacritic folding) with bm25 ordering and prefix tokens, plus a scarce-result fuzzy "did you mean" fallback (`fts5vocab` vocabulary + Damerau-Levenshtein) surfaced in the palette (ADR-081). The advanced-filters half shipped earlier via ADR-070.
- MAR-131 — Consolidate SQL migrations for 0.1.0 (2026-11-29): replaced the 80-file incremental history with 18 ordered **per-entity** migrations (libraries, identity, music, tv, media_items, taxonomy, people, media_metadata, media_technical, markers, playback, themes, ops, downloads, subtitles, trickplay, social, search). Final schema unchanged (62 tables / 72 indexes / 9 triggers, frozen `scripts/schema/0.1.0.schema` + `check-migration-schema.sh`); pre-baseline dev DBs must be recreated.
- MAR-162 — ADR-075 decomposition debt (2026-11-29): `dto/catalog.rs` split into 15 cohesive DTO submodules, `db/test_support.rs` into 17 domain-grouped seed/factory modules (public helpers re-exported), and the two flat catalog directories grouped into bounded-context subdirectories (core `services/catalog`: `libraries/`, `items/`, `collections/`, `home_feed/`; api `routes/catalog`: `library/`, `item/`, `collection/`, `metadata/`) with every historical flat module path preserved by parent re-export. Pure moves, no behavior/DTO/OpenAPI change; the `dto/catalog.rs` allowlist entry is gone. `write_actor/linkage.rs` (904 lines) and `browse_query/repo.rs` (629) stay as-is until the next change touches them.

## Closed / Deferred

- MAR-059 — Pre-resume recap: **closed** 2026-11-28 — not pursued; the metadata-sourced recap no longer fits the product.
- MAR-063 — "Add via URL/barcode" media request: **closed** — media requests is a users-only feature (MAR-079); the guest request surface was removed and barcode is out of scope.
