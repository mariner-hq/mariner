# Mariner Tasks

> Headline queue for ROADMAP.md. Each line is a task to pick up, not a spec;
> implementation detail lives in the linked ADR, feature doc, or plan. Active
> work sits at the top; everything below is pending.
>
> Note: the former MAR-158 was three unrelated tasks. They are now MAR-164
> (bitmap subtitle OCR), MAR-165 (backup/restore depth), and MAR-166
> (onboarding polish).

## Active (in flight)

- MAR-149 — Theming engine: declarative token/layout packages; Kid and Grandparent modes become built-in theme packs (UI only). ADR-089 (in flight). Phases 0–1 landed; phase 2 in progress; phases 3–4 open.

## Lane 1 — Table Stakes

- MAR-053 — Selectable audio tracks + per-show/per-item track memory (subtitle half shipped; audio blocked on audio-index serving).
- MAR-088 — Multi-language UI + auto locale detection.
- MAR-061 — Import wizard from Plex/Jellyfin/Emby.
- MAR-068 — Bulk metadata edit.
- MAR-079 — "Request something" inbox for non-admin users.
- MAR-098 — Real release/changelog source for the roadmap screen (UI + async states shipped; data still mock).
- MAR-099 — Custom home-screen row builder.
- MAR-141 — Configurable continue-watching ignore floor (currently hardcoded at 5%).
- MAR-142 — Remux webm output target for AV1/VP9.
- MAR-144 — HLS seek can lose audio until pause/resume (client-side repro + fix).
- MAR-160 — Finish the job-queue migration: move the Trickplay/Marker/Probe pools onto the shared catalog and delete the bespoke pools.

## Lane 2 — Trust & Transparency

- MAR-118 — Live transcode dashboard (per-session item/user/tier/progress/CPU; the HLS session data already exists).
- MAR-117 — 2FA/TOTP.

## Lane 3 — Together

- MAR-058 — Household activity presence ("who is watching what now").
- MAR-081 — Kid-safe policy: over-limit PIN gate + rating-text hiding (the kid home/layout ships as the MAR-149 kid theme pack).
- MAR-066 — Parental screen-time limits and access schedules (shares the model with MAR-109).
- MAR-052 — Device pairing, handoff & casting: QR device pairing, send-to-TV, LAN discovery, Chromecast (needs HLS subtitle renditions), gesture remote (absorbs MAR-057, MAR-065, MAR-075, MAR-083).
- MAR-096 — Client device management phase 2/3: stale-device pruning, admin rename/merge, native true device id.

## Lane 4 — AI Vision

- MAR-135 — Decide-don't-recommend: household-rhythm-aware autoplay with one-line reasoning.
- MAR-136 — Living archive of people: on-device face recognition over home videos.
- MAR-137 — Digest with a voice: local-model weekly note.
- MAR-164 — Bitmap subtitle OCR (PGS/VobSub → text), on-device and opt-in.
- MAR-167 — Find my movie.
- MAR-168 — Pre-resume summary.
- MAR-169 — AI-powered recommendation system.

## Lane 5 — Platform Maturity

- MAR-150 — Turtle mode
- MAR-108 — HDR tone mapping (zscale/tonemap chain).
- MAR-130 — Plugin SDK / developer tooling.
- MAR-109 — Managed profiles + access schedules.
- MAR-156 — Per-library metadata language.
- MAR-134 — Alternate-title / script search.
- MAR-111 — Subtitle ecosystem verification: verify and wire Podnapisi (OpenSubtitles/SubDL shipped).
- MAR-112 — Real-time library watching (inotify).
- MAR-159 — ASS subtitle burn-in in streaming (download burn-in shipped).
- MAR-133 — Local media assets & artwork: scan-time poster/backdrop discovery, client artwork upload, embedded container metadata, TV/episode NFO (absorbs MAR-113).
- MAR-115 — Music depth (lyrics, artist bios, gapless).
- MAR-116 — Push/email notifications.
- MAR-132 — Power/energy profiles: energy-saver/balanced/performance presets, idle shutdown scheduling (absorbs MAR-150, MAR-062).
- MAR-120 — AirPlay receiver (shares the casting substrate with MAR-052).
- MAR-051 — Live TV / DVR.
- MAR-165 — Backup/restore depth: version/downgrade guard, partial backups, retention + scheduled auto-backup, upload-restore, persistent restart indicator, at-rest encryption.
- MAR-163 — Hardware-probe exponential-backoff recovery (HLS).
- MAR-170 — Clients.

## Release Prep

- MAR-131 — Consolidate SQL migrations before 0.1.0.
- MAR-147 — Final cleanup & debt: comment/doc sweep, BrowseService split, typed smart-playlist storage, per-feature hook split, SearchPage dialog, browse/collection indexes (absorbs MAR-146).
- MAR-157 — Pre-release streaming environment gate: browser/device/hardware matrix, content re-verify, remux lifecycle, test gaps, docs sync (details in `docs/features/streaming-validation.md`).
- MAR-166 — Pre-0.1.0 onboarding journey polish.
- MAR-162 — ADR-075 decomposition debt: split write_actor core/handlers, dto/catalog submodules, test_support directory, group the two flat catalog dirs, regroup linkage/browse_query repo.