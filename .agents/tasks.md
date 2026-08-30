# Task Queue

> **Scope legend.** Tasks carrying a `Scope:` line (backend / frontend / mixed /
> infra) decide which `scripts/verify.sh` gates (ADR-032) and which doc-sync
> checklist in AGENTS.md apply.

## Active

> **In flight (re-opened after NAS acceptance):** MAR-125, MAR-127, MAR-128 —
> follow-ups tracked in `production-issues.md` (umbrella root, Issues 12/19/20).
> Broader open work: production-issues.md Issues 3, 7, 8, 9, 11–20 (metadata,
> streaming fixes, UX). The remaining implemented playback items
> (MAR-119/122–124/126/129) are in Done.

### MAR-125 — HLS full-GPU ladder (`scale_vaapi`, Fix F) — 🔴 re-opened 2026-08-30
Scope: backend

WI-3 of playback-improvements.md. Shipped 2026-08-29, but NAS acceptance found
the ladder fails on **10-bit HEVC** (the library's dominant codec class):
`scale_vaapi` has no `format=nv12` → P010 surfaces → "No usable encoding profile
found" → 4–5 s startup penalty + CPU-chain fallback per session (8-bit sources
work). **Open:** production-issues **Issue 19** — fix = `format=nv12` on the
scale_vaapi options + skip the ladder for non-VAAPI-decodable codecs (mpeg4 ASP).

### MAR-127 — HLS audio passthrough (ac3/eac3) (WI-6) — 🔴 re-opened 2026-08-30
Scope: backend + config + admin settings

WI-6 of playback-improvements.md. Shipped 2026-08-29; server-side verified (the
master advertises `ac-3`), but the `ac3,eac3` default breaks playback on desktop
Chrome (MSE has no AC-3 → hls.js has zero playable levels → endless loading).
**Open:** production-issues **Issue 12** — flip the default to off, or gate
passthrough on a client-capability signal.

### MAR-128 — HLS output video codec selection (HEVC/AV1) (WI-7)
Scope: backend + config + admin settings

WI-7 of playback-improvements.md. Shipped 2026-08-29 (encoder abstraction,
per-codec probe, fail-closed H.264). **NAS acceptance pending:**
`output_video_codec=hevc` on Edge/Safari and the AV1 fallback on VCN-2 were
never exercised — prod runs on the h264 default.

## Backlog

### Web backlog — value first, complexity second

> Ordered by value (daily impact + audience size), then complexity (low first).
> Sizes are one-lane dev-days at observed velocity (2026-08-26); web backlog ≈ 95 d.
> Borderline calls: MAR-059 stays here (explicitly **non-AI**); MAR-080's
> digest is AI-gated (summarization/personalization is AI's sweet spot);
> MAR-096 sits with the non-web clients (it exists to manage non-web devices).

1. MAR-045: Skip intro/credits (chapter/marker-based) — ≈3d
2. MAR-090: Backup/restore — ≈2d
3. MAR-053: Per-profile automatic subtitle & language memory — ≈2d
4. MAR-071: Configurable default subtitle/audio track rules — ≈2d
5. MAR-067: Scheduled jobs (trickplay, library scans, image actions, etc..) — ≈3d
6. MAR-088: Multi-language UI with auto device-locale detection — ≈5d
7. MAR-077: One-click setup wizard with auto-detected folders — ≈1d
8. MAR-069: Watch-time stats per user (and overall for admin) — ≈2d
9. MAR-049: Server-authoritative party mode — leader/observer model (≈5d): host plays via the normal per-user session; members join their own session at the host's position and follow-the-leader. Additive party service (membership, ready-check gate, chat on the events/activity path, position relay from the host's playback-state row) + player follower mode; only shared-core touch is a party-aware transcode-cap exemption.
10. MAR-061: Import wizard from Plex/Jellyfin/Emby — ≈8d
11. MAR-051: Live TV / DVR (≈12d) — layered subsystem, not a core refactor: channels + EPG (v1: M3U + XMLTV), live transcode + own `/live/*` segment routes (mirror the HLS route's canonicalize/prefix check), DVR scheduler transcodes to files the existing scanner ingests; player gains a live attach mode; no resume/history/trickplay for live.
12. MAR-082: Zero-setup guest share landing page — ≈1d
13. MAR-093: One-button "share my server" invite flow — ≈2d
14. MAR-068: Bulk metadata edit (apply a genre/rating/collection fix across many selected items at once) — ≈3d
15. MAR-079: "Request something" inbox for non-admin users — ≈4d
16. MAR-060: Smart duplicate-file detection with merge prompts — ≈3d
17. MAR-081: Kid-safe simplified home screen mode — ≈4d
18. MAR-066: Simple parental screen-time limits (separate from content rating) — ≈4d
19. MAR-050: Transcode-reason transparency (why this file is transcoding) — ≈1d
20. MAR-054: Smart unconfigured home screen ordering — ≈2d
21. MAR-076: Metadata match confidence UI (surfacing needs_review) — ≈1d
22. MAR-097: First-run guided tour / onboarding checklist — ≈1d
23. MAR-059: Auto-generated pre-resume recap (metadata-sourced, non-AI, spoiler-safe) — ≈4d
24. MAR-070: Chapter marker browsing/jump-to-chapter UI (backend marker support) — ≈3d
25. MAR-098: Roadmap/changelog screen — ≈1d
26. MAR-089: Grandparent mode (large-text, high-contrast, minimal UI) — ≈1d
27. MAR-063: "Add via URL/barcode" media request — ≈3d
28. MAR-099: Custom home screen row builder — ≈4d
29. MAR-058: Household activity presence (opt-in "who's watching where") — ≈4d
30. MAR-062: Idle/energy shutdown scheduling for home server hardware — ≈4d

### Platform gaps (mature-server baseline)

> Features mature media servers treat as baseline that Mariner doesn't have
> yet. Kept out of the web backlog because each one is a deliberate platform
> investment (sized in the 2026-08-26 roadmap analysis); ordered by value, not
> effort. Several build on items above (MAR-100 / MAR-053 / MAR-071).

- MAR-108: HDR tone mapping (HDR→SDR transcode via libplacebo/CUDA/VAAPI — needs a mariner-ffmpeg rebuild with tonemap filters). **Gate FLIPPED 2026-08-30:** WI-0's `color_transfer` is live — the prod DB has **6 HDR files** (`smpte2084`); re-opened per playback-improvements.md WI-8, build decision pending (zimg rebuild + zscale/tonemap chain)
- MAR-130: SDK / Developer Tools / Plugins system — public plugin API + developer tooling (from `reminders.md`, 2026-08-30)
- MAR-109: Managed profiles + access schedules (PIN-gated kid profiles, time-of-day restrictions, per-user home screen/language/limits)
- MAR-110: Metadata editor depth (image picker + upload, per-library fetcher/language policies, backdrop rotation — builds on MAR-100)
- MAR-134: Metadata enhancements — alternate-title / script search (production-issues Issue 3 follow-up). **API references:** TVDb `https://github.com/thetvdb/v4-api/blob/main/docs/swagger.yml` · TMDb `https://developer.themoviedb.org/openapi/tmdb-api.json` (from `reminders.md`, 2026-08-30)
- MAR-111: Subtitle ecosystem (provider download, HW-accelerated ASS burn-in with styling preserved, per-user defaults — builds on MAR-053/071)
- MAR-112: Real-time library watching (inotify — new files appear without a manual/scheduled scan)
- MAR-113: Embedded metadata + local media assets (MKV/MP4 tags, folder.jpg/poster.png beside files — NFO is already covered)
- MAR-133: Scan-time artwork discovery + client upload (local artwork beside files; upload from the web client — from `reminders.md`, 2026-08-30; overlaps MAR-113/MAR-110)
- MAR-114: Full-text search (FTS5) + advanced filters (year/genre/rating facets; needs the ADR-009 benchmark pass first)
- MAR-115: Music depth (lyrics/LRC display, artist bios + images, gapless playback)
- MAR-116: Push/email notifications (rides the existing webhooks/activity-feed EventBus)
- MAR-117: 2FA/TOTP for logins
- MAR-118: Live transcode dashboard (per-session stats, cancel, per-user limits — counters already exist)
- MAR-132: Settings profiles (Energy saver / Balanced / Performance) — server-side preset profiles (from `reminders.md`, 2026-08-30)
- MAR-120: AirPlay receiver (cast from Apple devices — DLNA/UPnP intentionally excluded: legacy protocol)

### Release prep (before 0.1.0)

- MAR-131: Consolidate the SQL migrations before 0.1.0 (from `reminders.md`, 2026-08-30)

### Non-web clients (grouped out — deliver with the mobile/TV apps)

- MAR-052: QR-code device pairing
- MAR-057: One-tap "send to TV" handoff
- MAR-065: Local network auto-discovery for mobile app
- MAR-075: Chromecast casting support
- MAR-083: Gesture-based mobile remote control
- MAR-096: Client device management screen

### AI-gated (build once AI is integrated into Mariner)

- MAR-055: "On this day" home-video resurfacing (AI curation/recognition)
- MAR-080: Automatic "what's new" weekly digest (AI summarization + personalization)
- MAR-085: Auto-generated movie night shuffle ("surprise me" queue — personalized recommendation)
- MAR-086: Photo-based cast recognition browsing (face recognition)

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
- MAR-026: Smart playlists
- MAR-027: Direct play streaming
- MAR-028: Software transcoding (ffmpeg)
- MAR-029: Hardware transcoding (NVENC)
- MAR-030: Subtitle tracks (discovery, extraction, WebVTT serving)
- MAR-031: HLS adaptive-bitrate streaming
- MAR-032: Auth (sessions, Argon2id)
- MAR-033: Multi-user (roles, per-user library access)
- MAR-034: Parental controls
- MAR-035: Remote access (TLS, forwarded headers, trusted proxies, reverse proxy docs)
- MAR-036: Guest sharing (time-limited tokens)
- MAR-037: Metadata provider gateway
- MAR-038: Public API documentation for third-party clients
- MAR-039: Docker packaging
- MAR-040: Single-binary build pipeline
- MAR-042: Contribution guidelines + open source licensing setup
- MAR-044: Trickplay scrubbing thumbnails
- MAR-046: Offline downloads / mobile sync
- MAR-048: Webhooks / activity feed
- MAR-122: Technical-info depth (profile/pix_fmt/color/channels)
- MAR-123: HLS session lifecycle (Fixes E/D/B/C + config)
- MAR-124: HLS pause watchdog (SIGSTOP/SIGCONT)
- MAR-126: Steady-state memory audit + NAS measurement — no code fix warranted (WI-4)
- MAR-119: mkv→fMP4 remux (v1 + v2 stream-then-finalize) — Chrome verified; Firefox deferred (Issue 17.4) (WI-5)
- MAR-129: AV1 on the NAS — verified: VCN-2 → dav1d software, no code (WI-9)
