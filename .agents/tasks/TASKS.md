# Mariner Tasks

> Headline implementation tasks for ROADMAP.md. Existing MAR-IDs carried over
> unchanged; new IDs (MAR-135+) added where the roadmap redesign merged or
> reframed tickets. No sub-steps — each line is a task to pick up, not a spec.

## Active (in flight)


## Lane 1 — Table Stakes
- MAR-090 — Backup/restore
- MAR-053 — Profile defaults subtitle/audio track rules subtitle & language memory
- MAR-067 — Scheduled jobs (trickplay, scans, image actions, markers)
- MAR-088 — Multi-language UI + auto locale detection
- MAR-077 — One-click setup wizard, auto-detected folders
- MAR-069 — Watch-time stats (per-user + admin)
- MAR-061 — Import wizard from Plex/Jellyfin/Emby
- MAR-068 — Bulk metadata edit
- MAR-079 — "Request something" inbox for non-admin users
- MAR-060 — Duplicate-file detection with merge prompts
- MAR-054 — Smart unconfigured home screen ordering
- MAR-059 — Pre-resume recap (metadata-sourced, non-AI, spoiler-safe)
- MAR-089 — Grandparent mode (large-text, high-contrast, minimal UI)
- MAR-063 — "Add via URL/barcode" media request
- MAR-099 — Custom home screen row builder
- MAR-070 — Chapter marker browsing/jump-to-chapter
- MAR-097 — First-run guided tour
- MAR-098 — Roadmap/changelog screen
- MAR-139 — Pre-extract + convert embedded subtitles at scan time (kills the 21–28 s first-serve latency)
- MAR-140 — Post-play screen: resume / back to browse / next episode
- MAR-141 — Configurable continue-watching ignore floor (lower from 5%)
- MAR-142 — Remux webm output target for av1/vp9
- MAR-144 — HLS seek can lose audio until pause/resume (client-side repro needed, hls.js)
- MAR-128 — Verify HLS codec selection (HEVC/AV1) on Edge/Safari + VCN-2 fallback
- MAR-145 — Streaming NAS re-verify pass: ac3 PCE fix on 5.1 sources (Dreamcatcher/1408), AV1 dav1d fallback chain, keyframe-less AV1 trickplay, Firefox remux engagement, remux seek-disable contract, MI Rogue Nation "Playback failed" recur check

## Lane 2 — Trust & Transparency
- MAR-050 — Transcode-reason transparency
- MAR-076 — Metadata match-confidence UI
- MAR-118 — Live transcode dashboard
- MAR-117 — 2FA/TOTP

## Lane 3 — Together
- MAR-082 — Zero-setup guest share landing page
- MAR-093 — One-button "share my server" invite flow
- MAR-058 — Household activity presence
- MAR-081 — Kid-safe simplified home screen mode (overlaps MAR-109)
- MAR-066 — Parental screen-time limits (separate from content rating; overlaps MAR-109)
- MAR-052 — QR-code device pairing
- MAR-057 — Send-to-TV handoff
- MAR-075 — Chromecast casting
- MAR-065 — Local network auto-discovery for mobile app
- MAR-083 — Gesture-based mobile remote control
- MAR-096 — Client device management screen

## Lane 4 — AI Vision
- MAR-135 — Decide-don't-recommend: household-rhythm-aware autoplay with one-line reasoning shown (builds on MAR-085)
- MAR-136 — Living archive of people: on-device face recognition over the home-video library, browsable by person (merges MAR-055 + MAR-086)
- MAR-137 — Digest with a voice: local-model weekly note, styled not algorithmic (re-scoped MAR-080)
- Suggested: start as an opt-in experimental track in parallel with Lane 1, not gated behind it

## Lane 5 — Platform Maturity
- MAR-148 — Advanced smart playlists
- MAR-149 — Theming and layouts
- MAR-150 — Turtle mode
- MAR-108 — HDR tone mapping (zscale/tonemap chain)
- MAR-130 — Plugin SDK / developer tooling
- MAR-109 — Managed profiles + access schedules
- MAR-110 — Metadata editor depth
- MAR-134 — Alternate-title / script search
- MAR-111 — Subtitle ecosystem (provider download, HW ASS burn-in)
- MAR-112 — Real-time library watching (inotify)
- MAR-113 — Embedded metadata + local media assets
- MAR-133 — Scan-time artwork discovery + client upload
- MAR-114 — Full-text search (FTS5) + advanced filters
- MAR-115 — Music depth (lyrics, bios, gapless)
- MAR-116 — Push/email notifications
- MAR-132 — Settings profiles (energy saver/balanced/performance)
- MAR-062 — Idle/energy shutdown scheduling
- MAR-120 — AirPlay receiver
- MAR-051 — Live TV / DVR
- MAR-143 — HLS per-request path canonicalize (security-sensitive)

## Release Prep
- MAR-131 — Consolidate SQL migrations before 0.1.0
- MAR-146 — Clean up the comments and docs
- MAR-147 — Final cleanup pass
