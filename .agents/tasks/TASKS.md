# Mariner Tasks

> Headline queue for ROADMAP.md. Each line is a task to pick up, not a spec;
> implementation detail lives in the linked ADR, feature doc, or plan. Active
> work sits at the top; everything below is pending.

## Active (in flight)

No standalone task active; the 0.1.1 train below is the current work.

## Release 0.1.1 (in flight)

- Comment sweep across Rust and web (ADR-012 enforcement; ~14.8k comment lines removed, 44%).
- Queue retry-history determinism (terminal status vs run-row write race).
- Records reconcile for the 0.1.0 release.
- Verification pass on `main`: the sweep is the first full gate run since the 0.1.0 tag.

## Lane 1 — Table Stakes

- MAR-178 — Probe state on the item: persist the probe outcome (`probe_state` + error/attempts) and expose it on `TechnicalInfoResponse`, so the player skips the wait for unprobeable files and the on-demand probe stops re-enqueueing doomed work. Proper fix for the null-summary spinner, superseding the client-side grace.

- MAR-053 — Selectable audio tracks + per-show/per-item track memory (subtitle half shipped; audio blocked on audio-index serving).
- MAR-088 — Multi-language UI + auto locale detection.
- MAR-061 — Import wizard from Plex/Jellyfin/Emby.
- MAR-068 — Bulk metadata edit.
- MAR-079 — "Request something" inbox for non-admin users.
- MAR-098 — Real release/changelog source for the roadmap screen (UI + async states shipped; data still mock).
- MAR-099 — Custom home-screen row builder.
- MAR-141 — Configurable continue-watching ignore floor (currently hardcoded at 5%).
- MAR-142 — Remux webm output target for AV1/VP9.
- MAR-150 — Turtle mode.
- MAR-172 — Next/Previous episode buttons in the player.
- MAR-173 — Episodes list in the player.
- MAR-174 — Start us on Github / Support us in Mariner.
- MAR-175 — Investigate fast party mode vs. slow solo sessions.
- MAR-176 — Load more revolution.
- MAR-177 — Mark watched.

_Deferred to 0.2.0 (0.1.0 shipped 2026-12-03 without them):_

- MAR-147 — Final cleanup & debt: **backend half done** (BrowseService split, typed smart-playlist, browse/collection indexes; A1/A2/P1/P2). Remaining: per-feature web hook split, SearchPage dialog. The comment/doc sweep is handled by the 0.1.1 comment sweep.
- MAR-157 — Streaming environment gate: **matrix/recorder artifact shipped** (`docs/features/device-matrix.md`); the actual browser/device/hardware runs, content re-verify and remux lifecycle evidence remain (details in `docs/features/streaming-validation.md`). The unprobeable-file player path is MAR-178.
- MAR-166 — Onboarding journey polish.

## Lane 2 — Trust & Transparency

- MAR-118 — Live transcode dashboard (per-session item/user/tier/progress/CPU; the HLS session data already exists).
- MAR-117 — 2FA/TOTP.
- MAR-171 — Notifications system.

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

