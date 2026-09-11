# Mariner Completed

> Shipped work, regrouped into ROADMAP.md's five lanes for continuity.
> Same MAR-IDs as the original Done list — no renumbering, just resorted.

## Lane 1 — Table Stakes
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
- MAR-031 — HLS adaptive-bitrate streaming
- MAR-044 — Trickplay scrubbing thumbnails
- MAR-045 — Skip intro/credits
- MAR-046 — Offline downloads / mobile sync
- MAR-119 — mkv→fMP4 remux
- MAR-129 — AV1 playback verified on NAS
- MAR-154 — Home "up next" rail (next episode per show, after the furthest finished one)

## Lane 2 — Trust & Transparency
- MAR-013 — API scaffolding (Axum, health, OpenAPI)
- MAR-038 — Public API documentation for third-party clients
- MAR-042 — Contribution guidelines + open source licensing
- MAR-122 — Technical-info depth (profile/pix_fmt/color/channels shown, not hidden)
- MAR-121 — Drop file page cache on probe/trickplay/scan teardown (the memory floor)
- MAR-126 — Steady-state memory audit + NAS measurement

## Lane 3 — Together
- MAR-032 — Auth (sessions, Argon2id)
- MAR-033 — Multi-user (roles, per-user library access)
- MAR-034 — Parental controls
- MAR-035 — Remote access (TLS, forwarded headers, trusted proxies)
- MAR-036 — Guest sharing (time-limited tokens)
- MAR-049 — Server-authoritative party mode (in-memory rooms, server-owned timeline, shared HLS session, web lobby + player mode + nav discovery; guests deferred)

## Lane 4 — AI Vision
- Nothing shipped yet — this lane is next, not behind

## Lane 5 — Platform Maturity
- MAR-037 — Metadata provider gateway
- MAR-039 / MAR-040 — Docker packaging + single-binary build pipeline
- MAR-048 — Webhooks / activity feed
- MAR-123 — HLS session lifecycle
- MAR-124 — HLS pause watchdog (SIGSTOP/SIGCONT)
- MAR-125 — HLS full-GPU ladder fixed for 10-bit HEVC (`scale_vaapi` nv12) + non-VAAPI codec gate + AV1 decode-capability probe
- MAR-127 — HLS audio passthrough default flipped off (Chrome-safe; opt-in whitelist)
