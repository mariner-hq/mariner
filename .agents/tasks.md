# Task Queue

> **Scope legend.** Tasks under `## Active` carry a `Scope:` line
> (backend / frontend / mixed / infra). It decides which
> `scripts/verify.sh` gates (ADR-032) and which doc-sync checklist in
> AGENTS.md apply.

## Active

### MAR-122 — Technical-info depth: profile / pix_fmt / color / audio details
Scope: backend

Store what ffprobe already reports (video_profile, video_pix_fmt, color_transfer,
color_primaries, audio_channels, audio_sample_rate) on the `media_technical_info`
summary row so playback decisions stop guessing (WI-0 of playback-improvements.md).
**Implemented 2026-08-29** — migration, probe parser, write-actor upsert, DTO,
OpenAPI + client regenerated, ERD synced; tests green (core 1127, api 347).

### MAR-123 — HLS Batch 1: session lifecycle (Fixes E/D/B/C + config)
Scope: backend

Fix E `end_session` removes the dir itself · Fix D completed-session teardown
watcher (task outlives the transcode, reaped after teardown_grace) · Fix B segment
page-cache drop at teardown · Fix C honest decode engagement (boot probe requires
the `Decode to surface` marker + probes HEVC Main-10 too) · config
`[hls] pause_grace_seconds` / `teardown_grace_seconds` (full ADR-015 surface).
WI-1 of playback-improvements.md. **Implemented 2026-08-29** — tests green.

### MAR-124 — HLS Batch 2: transcode pause watchdog (SIGSTOP/SIGCONT, Fix A)
Scope: backend

Suspend the ffmpeg process (SIGSTOP) when no `.ts` segment has been requested
for `hls.pause_grace_seconds` (playlist polls don't count), resume (SIGCONT) on
the next segment request. SessionEntry gains `transcode_pid`/`paused`/
`last_segment_request`; the session task ticks a 5 s pause check; `serve_hls_file`
calls `HlsService::note_segment_request` for `.ts` paths only;
`HlsTranscodeHandle::pid` exposes the child pid. WI-2 of playback-improvements.md.
**Implemented 2026-08-29** — Linux signal round-trip + suspend/resume/skip tests;
core 1130, api 347, clippy clean.

### MAR-125 — HLS Batch 3: full-GPU ladder (`scale_vaapi`, Fix F)
Scope: backend

VAAPI sessions keep frames on the GPU end-to-end: `-hwaccel_output_format vaapi`
+ `scale_vaapi` per tier (no download → CPU scale → `hwupload` round-trip),
gated by `[hls] full_gpu_ladder` (default true, full ADR-015 surface). Ladder
stages retry down a chain on startup failure — GPU ladder → CPU chain (same
encoder) → software. `tier_filter_chain` extracted for unit tests. WI-3 of
playback-improvements.md. **Implemented 2026-08-29** — core 1132, api 347,
clippy clean; NAS acceptance (Part 2) pending.

### MAR-126 — Steady-state memory / "images" question
Scope: backend

Root-cause the ~623 MiB post-scan retained footprint (WI-4). Audit (2026-08-29):
**no in-memory image retention exists** — all serving paths stream from disk;
every in-process map is bounded. The retained figure is kernel page cache
(image serving + probe reads) + runtime working set — reclaimable, by-design.
Deliverable: audit + NAS measurement protocol recorded in `docs/benchmarks.md`;
production-issues entry tightened. **Audit + docs done 2026-08-29** — NAS
measurement (memory.stat anon/file split) pending user run; no code fix
warranted unless the split shows large anon.

### MAR-119 — Direct Stream: mkv→fMP4 remux (WI-5)
Scope: backend + web

The CPU-free middle ground between direct play and transcode: sources whose
codecs the browser plays but whose container it can't (h264/hevc/av1/vp9 in
matroska/avi/flv/webm) are stream-copied (`-c copy`) into a cached fragmented
MP4. `TranscodeService::can_remux` beside `can_direct_play`; `services/remux.rs`
(runner + semaphore + in-flight dedup + TTL cleanup); `/stream` is a three-way
decision direct-play → remux → transcode; `[remux]` config (cache_dir/
max_concurrent/ttl_seconds, full ADR-015 surface); player `decidePlaybackMode`
probes `video/mp4; codecs=…` and requests the remux URL. **v2
stream-then-finalize (the agreed contract, 2026-08-29 — see
playback-improvements.md WI-5 §v2):** a first play streams the growing fMP4
(chunked 200, seek disabled + "~1 min" hint), the `.done` marker flips the
same URL to Range serving, the player polls HEAD and swaps `src`;
`start_seconds` anchors the remux at the playhead (resume/far-seek starts
instantly); a far-seek during growth re-anchors (cancels the old job); closing
mid-growth keeps the job for a rewatch cache-hit (hybrid). WI-5 of
playback-improvements.md.
**Implemented 2026-08-29 (v1 + v2)** — workspace tests green (core 1158, api
352, mariner 9, bench 3), clippy clean, OpenAPI + client regenerated, web lint
+ tsc + 900 tests + build green; NAS acceptance (Part 2) pending.

### MAR-127 — HLS audio passthrough (ac3/eac3) (WI-6)
Scope: backend + config + admin settings

Stop downconverting ac3/eac3 tracks to 128k AAC stereo: sources whose primary
audio codec is whitelisted get `-c:a copy` per variant, preserving the 5.1
bitstream. `HlsAudioMode` (Reencode | Passthrough) in `hls.rs`;
`audio_mode_for` decides from the probed source codec + the configured
whitelist; `hls.audio_passthrough_codecs` (default `["ac3", "eac3"]`,
verified on ffmpeg 8/9 — the muxer accepts per-variant copy and the master
CODECS advertises `ac-3`, so hls.js filters for engines that can't play it);
new `SettingKind::StringList` for the admin panel (comma-separated text
field). dts/truehd stay AAC (no MSE support; TrueHD can't mux to TS). WI-6 of
playback-improvements.md.
**Implemented 2026-08-29 (part of the squashed `ed3d7cf0`)** — workspace tests green (core
1169, api 352, mariner 9, bench 3), clippy clean, web lint + tsc + 904 tests
+ build green; NAS acceptance (Part 2) pending. **Firefox note (user
decision):** Firefox can't play ac3 in TS MSE, so an ac3 source's all-ac3
variants would filter out there — the documented remedy is disabling the
whitelist (`audio_passthrough_codecs = []`); a mixed ac3+AAC ladder is a
conscious non-goal for now.

### MAR-128 — HLS output video codec selection (HEVC/AV1) (WI-7)
Scope: backend + config + admin settings

Stop hard-coding H.264 output: generalize the encoder abstraction to
codec×mechanism (`LadderEncoder`, `OutputCodec {h264, hevc, av1}` —
`H264Encoder`/`H264EncoderMechanism`/`probe_h264_encoder` renamed).
`[hls] output_video_codec` (default `"h264"`; `hevc`/`av1` are hardware-only —
software HEVC/AV1 is too slow for a live ladder). Resolution: the mechanism's
H.264 encoder is probed first (the mechanism gate); a non-H264 codec gets its
OWN probe and fails CLOSED to the H.264 ladder on any failure (no mechanism,
unsupported codec×mechanism pair, or a failed per-codec probe like `av1_vaapi`
on VCN-2). Auto-detect resolves the codec against the DETECTED mechanism (the
config device id is still `"none"` there). ffmpeg vocabulary verified first:
libx265 accepts the x264 preset + GOP flags; libaom-av1 uses `-cpu-used` and
must NOT receive `-preset`/`-keyint_min`/`-flags:+cgop`. WI-7 of
playback-improvements.md.
**Implemented 2026-08-29 (part of the squashed `ed3d7cf0`)** —
workspace tests green (core 1179, api 352, mariner 9, bench 3), clippy clean,
web lint + tsc + 904 tests + build green; NAS acceptance (Part 2) pending.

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

- MAR-108: HDR tone mapping (HDR→SDR transcode via libplacebo/CUDA/VAAPI — needs a mariner-ffmpeg rebuild with tonemap filters). **Parked 2026-08-29 (WI-8 gate):** undeterminable until WI-0's `color_transfer` ships to the NAS — current prod data has no HDR-detection column; re-open per playback-improvements.md WI-8

### MAR-129 — AV1 on the NAS — verification (WI-9)
Scope: verification only (no code)

**Verified 2026-08-29 (user-run):** NAS APU = Ryzen 7 5825U (Barcelo, VCN-2);
the VAAPI debug probe on a real AV1 file returned `Decode to surface` count 0 →
no AV1 hardware decode exists on VCN-2. All 581 AV1 files decode via dav1d
software: zero cost on direct play, ~1.5–2 cores/session only when transcoding
or generating trickplay. No code changes; verdict recorded in
`streaming-capabilities.md` Gap 6 and playback-improvements.md WI-9.
- MAR-109: Managed profiles + access schedules (PIN-gated kid profiles, time-of-day restrictions, per-user home screen/language/limits)
- MAR-110: Metadata editor depth (image picker + upload, per-library fetcher/language policies, backdrop rotation — builds on MAR-100)
- MAR-111: Subtitle ecosystem (provider download, HW-accelerated ASS burn-in with styling preserved, per-user defaults — builds on MAR-053/071)
- MAR-112: Real-time library watching (inotify — new files appear without a manual/scheduled scan)
- MAR-113: Embedded metadata + local media assets (MKV/MP4 tags, folder.jpg/poster.png beside files — NFO is already covered)
- MAR-114: Full-text search (FTS5) + advanced filters (year/genre/rating facets; needs the ADR-009 benchmark pass first)
- MAR-115: Music depth (lyrics/LRC display, artist bios + images, gapless playback)
- MAR-116: Push/email notifications (rides the existing webhooks/activity-feed EventBus)
- MAR-117: 2FA/TOTP for logins
- MAR-118: Live transcode dashboard (per-session stats, cancel, per-user limits — counters already exist)
- MAR-120: AirPlay receiver (cast from Apple devices — DLNA/UPnP intentionally excluded: legacy protocol)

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
