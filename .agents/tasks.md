# Task Queue

> **Scope legend.** Tasks under `## Active` carry a `Scope:` line
> (backend / frontend / mixed / infra). It decides which
> `scripts/verify.sh` gates (ADR-032) and which doc-sync checklist in
> AGENTS.md apply.

## Active

- ADI-001: Multi-provider metadata enrichment + multi-provider IDs (`docs/plans/metadata-provider-and-id-architecture.md`, ADR-067) — Phases 0–5 + 7 implemented (Phase 6 dropped: zero legacy data). Working-tree only, uncommitted on `feat/library-item-dto`; awaiting per-phase review + merge. DoD docs (ADR-067, `architecture.md`, `context.md`) updated; commit them with the code (D10: the plan file itself stays uncommitted).

## Backlog
 
- MAR-049: Server-authoritative party mode (shared playback sessions, with watch-together ready-check start gate)
- MAR-050: Transcode-reason transparency (why this file is transcoding)
- MAR-051: Live TV / DVR (tuner + EPG) -- flagged v2, not v1
- MAR-052: QR-code device pairing
- MAR-053: Per-profile automatic subtitle language memory
- MAR-054: Smart unconfigured home screen ordering
- MAR-055: "On this day" home-video resurfacing
- MAR-057: One-tap "send to TV" handoff
- MAR-058: Household activity presence (opt-in "who's watching where")
- MAR-059: Auto-generated pre-resume recap (metadata-sourced, non-AI, spoiler-safe)
- MAR-060: Smart duplicate-file detection with merge prompts
- MAR-061: Import wizard from Plex/Jellyfin/Emby
- MAR-062: Idle/energy shutdown scheduling for home server hardware
- MAR-063: "Add via URL/barcode" media request
- MAR-065: Local network auto-discovery for mobile app
- MAR-066: Simple parental screen-time limits (separate from content rating)
- MAR-067: Per-library scan schedule (nightly/weekly, not just manual/on-demand)
- MAR-068: Bulk metadata edit (apply a genre/rating/collection fix across many selected items at once)
- MAR-069: Watch-time stats per user (simple "you watched X hours this month" summary)
- MAR-070: Chapter marker browsing/jump-to-chapter UI (backend marker support)
- MAR-071: Configurable default subtitle/audio track rules
- MAR-075: Chromecast casting support
- MAR-076: Metadata match confidence UI (surfacing needs_review)
- MAR-077: One-click setup wizard with auto-detected folders
- MAR-079: "Request something" inbox for non-admin users
- MAR-080: Automatic "what's new" weekly digest
- MAR-081: Kid-safe simplified home screen mode
- MAR-082: Zero-setup guest share landing page
- MAR-083: Gesture-based mobile remote control
- MAR-085: Auto-generated movie night shuffle ("surprise me" queue)
- MAR-086: Photo-based cast recognition browsing
- MAR-088: Multi-language UI with auto device-locale detection
- MAR-089: Grandparent mode (large-text, high-contrast, minimal UI)
- MAR-090: Plain-language backup/restore wizard
- MAR-091: Family profile avatars with PIN-free quick-switch
- MAR-093: One-button "share my server" invite flow
- MAR-094: Read-only public library page
- MAR-096: Client device management screen
- MAR-097: First-run guided tour / onboarding checklist 
- MAR-098: Plain-language roadmap/changelog screen
- MAR-099: Custom home screen row builder
- MAR-045: Skip intro/credits (chapter/marker-based)
- MAR-041: Donation/support page setup
- MAR-043: Benchmark suite (scan speed, idle RAM) vs Jellyfin
- MAR-047: Cross-server watch-state sync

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
