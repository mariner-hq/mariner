# Mariner Tasks

> Headline implementation tasks for ROADMAP.md. Existing MAR-IDs carried over
> unchanged; new IDs (MAR-135+) added where the roadmap redesign merged or
> reframed tickets. No sub-steps — each line is a task to pick up, not a spec.

## Active (in flight)

## Lane 1 — Table Stakes
- MAR-053 — Profile defaults subtitle/audio track rules subtitle & language memory — DESCoped 2026-10-05: the subtitle global prefs shipped in MAR-155; the audio half is blocked on serving, not preferences — session playback maps only the primary audio stream (`-map 0:a:0` in `crates/media/src/hls.rs`, `0:a:0?` in `crates/media/src/remux.rs`), so selectable audio tracks need an audio-index serving design first. Per-show/per-item track memory follows that design.
- MAR-088 — Multi-language UI + auto locale detection
- MAR-061 — Import wizard from Plex/Jellyfin/Emby
- MAR-068 — Bulk metadata edit
- MAR-164 — Explore discovery sections (MAR-079 follow-up): add provider discovery (TMDb trending/popular/upcoming), define the four-section Explore home, cache the rows, and keep the existing in-library tags. The search/request tabs shipped in MAR-079.
- MAR-165 — Request inbox refactor leftovers (MAR-079 follow-up): split `ExploreTab`/the admin row into presentational components (ADR-033); move the `media_requests` admin `provider_ids` join into the provider-id repository (ADR-014); type the remaining request query filters (search media type, admin status — ADR-024); decide provider-search metadata vs the parental ceiling (TMDb `adult` / ratings) and the global request-event SSE visibility (per-principal fan-out); plus the remaining Low/Nit items from the four-sweep gauntlet. The discriminated `NewMediaRequest` snapshot (ADR-026), URL-owned request state (ADR-040), `.agents/context.md` (ADR-028), service orchestration (ADR-022), typed response/create DTOs and concurrency/sanitization fixes shipped in the hardening passes.
- MAR-059 — Pre-resume recap (metadata-sourced, non-AI, spoiler-safe)
- MAR-089 — Grandparent mode (MAR-155 only declares the profile `kind`; accessible shell/rendering deferred here)
- MAR-099 — Custom home screen row builder
- MAR-098 — Roadmap/changelog screen (UI shape + async states done; real release/changelog source still mock-backed, blocked on v0.1.0 content)
- MAR-141 — Configurable continue-watching ignore floor (lower from 5%)
- MAR-142 — Remux webm output target for av1/vp9
- MAR-144 — HLS seek can lose audio until pause/resume (client-side repro needed, hls.js)
- MAR-160 — Background-job queue (on-demand jobs): the ADR-079 scheduler dispatches only periodic tasks — add an on-demand queue engine that resolves the *same* `Job` catalog, backed by a one-off jobs store carrying progress + cancel, with `Job` gaining `retry`/`concurrency`/`priority` and progress pushed over SSE. Fills the `JobContext::config` payload slot the scheduler reserved. Generic: trickplay, marker analysis, subtitle warm, and the downloads redesign (MAR-161) all want it; a leaf `mariner-jobs` crate for the pure primitives is the likely shape (ADR-073's crate bar).
- MAR-161 — Downloads overhaul (adaptive + async): today's download is a synchronous server-side transcode — no progress or cancel, a server-cached rendition, the manager empty while it runs, and the CPU pinned. Phase 1: instant original-file passthrough (`Content-Disposition`, Range) with an adaptive "can this device play it?" fallback to a compatible copy. Phase 2: the compatible-copy transcode moved onto the MAR-160 queue — async, `ffmpeg -progress`, cancellable, hardware-accelerated (mirror the HLS `LadderEncoder`), with progress in the dialog and the manager. Split out of MAR-046.

## Lane 2 — Trust & Transparency
- MAR-118 — Live transcode dashboard
- MAR-117 — 2FA/TOTP

## Lane 3 — Together
- MAR-058 — Household activity presence
- MAR-081 — Kid-safe simplified home screen (shell + tile nav + rating-text hiding ship; a dedicated simplified home layout and the over-limit PIN gate remain — the PIN override endpoint already exists, security-sensitive; overlaps MAR-109)
- MAR-066 — Parental screen-time limits (separate from content rating; overlaps MAR-109)
- MAR-052 — QR-code device pairing
- MAR-057 — Send-to-TV handoff
- MAR-075 — Chromecast casting (needs HLS subtitle renditions — `#EXT-X-MEDIA:TYPE=SUBTITLES` in the master playlist / an out-of-band wrapped master — so native/cast players get subtitles; the web player uses a JS WebVTT overlay and is unaffected). Burn-in rendering is tracked separately in MAR-159.
- MAR-065 — Local network auto-discovery for mobile app
- MAR-083 — Gesture-based mobile remote control
- MAR-096 — Client device management screen (phase 1 ships: device grouping, token, last-seen, rename/revoke/merge; phase 2 merge polish + stale cleanup, phase 3 native true id remain)

## Lane 4 — AI Vision
- MAR-135 — Decide-don't-recommend: household-rhythm-aware autoplay with one-line reasoning shown (builds on MAR-085)
- MAR-136 — Living archive of people: on-device face recognition over the home-video library, browsable by person (merges MAR-055 + MAR-086)
- MAR-137 — Digest with a voice: local-model weekly note, styled not algorithmic (re-scoped MAR-080)
- MAR-158 — Bitmap subtitle OCR (PGS/VobSub → text): decode bitmap subtitle frames, OCR each cue, reassemble a timed text track, cache it like any other text track. Runs on-device; adds an OCR runtime dependency (opt-in), which is why it lives in the AI lane rather than core extraction. Split out of MAR-111.
- Suggested: start as an opt-in experimental track in parallel with Lane 1, not gated behind it

## Lane 5 — Platform Maturity
- MAR-149 — Theming and layouts
- MAR-150 — Turtle mode
- MAR-108 — HDR tone mapping (zscale/tonemap chain)
- MAR-130 — Plugin SDK / developer tooling
- MAR-109 — Managed profiles + access schedules
- MAR-156 — Per-library metadata language (split out of MAR-155: metadata language is a library attribute, not a profile preference; provider client bound per library at scan time)
- MAR-134 — Alternate-title / script search
- MAR-111 — Subtitle ecosystem: provider download shipped and hardened — OpenSubtitles (live-validated; episode searches anchor on the show's parent ids), SubDL (official API, keyed), Podnapisi (keyless, shape from a reference client), per-provider config + admin settings, the episode-anchor fix in the provider query and on the item-detail / continue-watching / mini-player surfaces, and provider round-trip tests. Remaining — Podnapisi live-service verification (⚠️ unverified). Bitmap OCR / HW ASS burn-in split to MAR-158 / MAR-159.
- MAR-112 — Real-time library watching (inotify)
- MAR-159 — ASS subtitle burn-in (libass / GPU overlay): render styled ASS subtitles into the streamed/downloaded video instead of the lossy WebVTT conversion. Filter-graph integration after scale and the existing hardware upload tail; session/cache keys must include the selected track. The download subtitle burn-in in MAR-046 is the first slice. Split out of MAR-111.
- MAR-113 — Embedded metadata + local media assets
- MAR-133 — Scan-time artwork discovery + client upload
- MAR-115 — Music depth (lyrics, bios, gapless)
- MAR-116 — Push/email notifications
- MAR-132 — Settings profiles (energy saver/balanced/performance)
- MAR-062 — Idle/energy shutdown scheduling
- MAR-120 — AirPlay receiver
- MAR-051 — Live TV / DVR
- MAR-158 — Backup/restore depth (migration/version compatibility guard incl. downgrade protection, partial/entity backups, retention + scheduled auto-backup, restore-from-upload, persistent/global restart-required indicator, optional at-rest encryption)
- MAR-163 — Hardware-probe exponential-backoff recovery (HLS): the `[hardware]` encoder probe runs once at boot (`crates/mariner/src/main.rs`) and fails closed to software until restart, so a GPU that recovers later is never re-probed (per-session fallback already covers transient session failures — this closes the boot-probe lockout). Extract the boot resolution into `resolve(config, output_codec)`, make `HlsService`'s encoder + AV1 state a shared `Arc<RwLock<…>>`, and start a background supervisor only when the boot probe failed: re-run the full resolution after `min(base * 2^attempt, max)` (default 30 s → 15 min), probe immediately on a `device_fingerprint` change, then swap the state and publish `hardware.recovered`. Add `[hardware.recovery]` (`enabled`, `base_seconds`, `max_seconds`) + admin status (`resolved`, `degraded`, `last_error`, `next_probe_in`). Phase 2: re-arm the backoff from consecutive per-session HW fallbacks so a GPU that dies after boot gets the same recovery. Precedent: trickplay's device-change/grace breaker (`crates/media/src/trickplay.rs`).

## Release Prep
- MAR-131 — Consolidate SQL migrations before 0.1.0
- MAR-146 — Clean up the comments and docs
- MAR-147 — Final cleanup pass
  - Split `BrowseService` (ADR-027): it now owns the listing engine *and* single-item
    detail (`get_item`, `trailers_for_item`, `companies_for_item`,
    `resolve_episode_poster_fallback`) *and* technical info
    (`get_technical_info`, `get_technical_info_or_request_probe`). Move the
    item-detail half into `ItemService` (which already owns the delete path) and
    the probe/technical half into its own service; the browse engine keeps only
    `query_entries`/`count_entries`/`query_favorites` + the scope adapters.
  - Type the smart-playlist storage (`rules: Json<serde_json::Value>` +
    `sorts: Option<String>`): store `Json<Option<FilterNode>>` and a
    `SortKeys` newtype that decodes the `field_direction` token list, so the
    service's `filter_from_json`/`filter_to_json`/`parse_sort_keys`-on-read
    fallibility disappears (ADR-024).
  - Split `web/src/hooks/use-items.ts` (12 unrelated hooks: item/show/season
    detail, technical info, related, favorites toggle, search, home feed,
    progress map, resume row) into per-feature hook files (ADR-033/065).
  - Reconcile the `SearchPage` route-as-modal with the shared `Dialog`
    primitive (ADR-049) or document why the route-driven palette is exempt.
  - Back the new sort keys with indexes and re-benchmark (ADR-009): several
    `ORDER BY` columns have no index, and the items ∪ shows `UNION ALL`
    defeats `idx_media_items_browse`; per-keystroke browse requests also
    deserve a measured look. Same pass: `CollectionService::list` counts each
    card with its own `count_entries` call (N+1 over the user's collections) —
    either add a grouped engine count (`GROUP BY collection_id`) or show the
    benchmark that says it does not matter.
- MAR-157 — Pre-release streaming environment gate (absorbs MAR-128 / MAR-145 /
  MAR-143): run the full playback/codec matrix on real hardware + browsers,
  record the findings, fix whatever the gate surfaces, close the automated-test
  gaps, and sync the streaming docs. No net-new feature work unless a check
  fails.
  - Browser matrix (Chrome · Edge · Firefox · Safari, desktop): direct vs remux
    vs HLS per source kind — h264/hevc/av1/vp9, 8- vs 10/12-bit, ac3/eac3 5.1 —
    resolving the remaining ⚠ cells (`docs/streaming-capabilities.md` §3–§5,
    incl. Safari×AV1 and Chrome/Edge×HEVC MSE); Firefox remux engagement (mkv
    h264+aac must pick Direct Stream, not HLS).
  - Hardware matrix on the NAS: VAAPI (VCN-2, no AV1 decoder block) / NVENC /
    QSV; `hls.output_video_codec` h264/hevc/av1 selection + per-codec startup
    probe + H.264 fail-closed; AV1 dav1d decode + HW-encoder fallback chain.
  - Content re-verify: ac3 5.1 PCE fix (Dreamcatcher / 1408), keyframe-less AV1
    trickplay (the av1an chunk-concat remux), and the MI Rogue Nation
    "Playback failed" recurrence — capture the exact file/title + browser so the
    check is reproducible.
  - Remux lifecycle: growing-phase seek-disable ("~1 min" hint), `.done`
    finalize flip, far-seek re-anchor, close-mid-growth cache-hit.
  - Automated-test gaps: symlink-containment test for `normalize_hls_path`
    (landed, `crates/api/src/routes/media/hls.rs`); add coverage for any path
    the gate finds untested.
  - Docs: update `docs/streaming-capabilities.md` cells +
    `docs/features/streaming-validation.md` "Open next steps" with the tested
    device/browser versions and results; recreate/sync `.agents/context.md`.
  - Candidate fixes if a check fails: null-summary player stall (grace → HLS
    fallback → one refetch, `PlayerProvider.tsx`; documented in
    `streaming-validation.md` §items-without-probe); optionally extend the
    remux whitelist to ac3/eac3 (~90 items → zero-CPU).
- MAR-158 — Pre-0.1.0 onboarding journey polish (MAR-077 follow-up): re-walk
  register → detect folders → create libraries → scan → home against a fresh
  install; revisit the hard register → `/setup` redirect and the per-step
  "skip for now" (no re-entry point once skipped); polish wizard copy, layout,
  and empty/error states. UI/UX only — the wizard's behavior is verified and
  closed.
- MAR-162 — ADR-075 decomposition debt (crate-agnostic, pure moves): the
  browse/search/home work shrank `write_actor/enrich.rs` (1129 → 857) by
  splitting out `scores.rs`/`artwork.rs`, but several units still sit at or
  past the ADR-075 trigger. (1) `crates/db/src/write_actor/mod.rs` (~1308
  non-test) is a façade that grew logic — split the `WriteActor` core
  (connection, dispatch loop, `WriteError`) from the handler re-exports it
  currently carries. (2) `crates/api/src/routes/dto/catalog.rs` (~1748) →
  `dto/catalog/` submodules (items/shows/people/…), parent re-exports the
  names. (3) `crates/db/src/test_support.rs` (~2171) → `test_support/`
  directory. (4) Two flat directories past ~10 modules — `core/services/
  catalog/` (15) and `api/routes/catalog/` (18) — group into bounded-context
  subdirs, parent re-exporting the historical flat names. (5) `linkage.rs`
  (~904) and `browse_query/repo.rs` (~946) are approaching the line; regroup
  them when the next change touches them. Every step is a pure move: no public
  path changes (ADR-075 façade rule).

## Closed / Deferred
- MAR-063 — "Add via URL/barcode" media request: **closed**. Media requests is
  a users-only feature (tracked by MAR-079); the guest request surface was
  removed and barcode is out of scope.

