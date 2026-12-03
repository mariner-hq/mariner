# Mariner Roadmap

> Five lanes, each describing what the lane is *for* and which features —
> shipped or planned — are the concrete attraction that delivers on it.
> See `TASKS.md` for the headline queue and `COMPLETED.md` for what's already
> shipped. Shipped work stays in the story; it is not re-listed as "ahead".

## Lane 1 — Table Stakes
**Vision:** Mariner should never lose a comparison to Jellyfin/Plex on
basic competence. This lane isn't where anyone falls in love with Mariner —
it's where nobody has a reason to leave.

**Delivers on it:** the scanning/metadata/playback foundation — scanner,
TMDb/TVDb/MusicBrainz, NFO import, direct play, software and hardware
transcoding, subtitle tracks, HLS ABR, trickplay, offline downloads, resume,
smart playlists, skip intro/credits, backup/restore, scheduled jobs, one-click
setup, watch-time stats, duplicate review, and onboarding (all shipped).
Still ahead: multi-language UI, a Plex/Jellyfin/Emby import wizard, bulk
metadata editing, per-profile audio-track selection and memory, a real
release/changelog source, a custom home-row builder, a configurable
continue-watching floor, and a webm remux target.

## Lane 2 — Trust & Transparency
**Vision:** Mariner tells you the truth about what it's doing, instead of
hiding behind a spinner or a black box. This is the lane that earns
technical users' confidence and, done right, becomes invisible for
everyone else.

**Delivers on it:** open source licensing and public API docs, technical-info
depth that shows real profile/codec/color data instead of hiding it, an honest
steady-state memory audit backing the resource-floor claim, transcode-reason
transparency, and metadata match-confidence (all shipped). Still ahead: a live
transcode dashboard and 2FA. The design bar for everything still ahead: this
information should be available, never mandatory reading.

## Lane 3 — Together
**Vision:** Watching together should feel as easy as it does on the
platforms that get sued for making it easy the wrong way — Mariner gets
there by syncing playback and access, never by sharing files across
accounts. This is the social layer that doesn't put the project at legal
risk.

**Delivers on it:** auth, multi-user roles, parental controls, remote access,
time-limited guest-sharing tokens, server-authoritative party mode, a
zero-setup guest landing page, and the one-button "share my server" invite
(all shipped) form the access-control and watch-together backbone. Still
ahead: household activity presence, the kid-safe policy (over-limit PIN gate
and rating-text hiding), screen-time limits, and one device
pairing/handoff/casting epic — QR device pairing, send-to-TV, LAN discovery,
Chromecast, and gesture remote.

## Lane 4 — AI Vision
**Vision:** the one lane a centralized platform structurally cannot
copy. Everything here runs on-device, on one household's actual life, with
nothing to sell and nowhere for the data to go — that constraint is the
product, not a limitation of it. Nothing has shipped here yet; it's the
lane most worth front-loading ambition into rather than treating as a
gated afterthought.

**Delivers on it (all still ahead):** a decide-don't-recommend autoplay that
knows the household's rhythms well enough to just start the right thing, with
one honest line of reasoning shown instead of an endless browsing screen; a
living archive of people — on-device face recognition turning the home-video
library into browsable people and moments instead of folders, something no
cloud platform could sincerely ask permission for; a weekly digest with an
actual voice — a small local model, styled and specific, that reads like a
note from someone who knows the household instead of an algorithmic row; and
on-device bitmap-subtitle OCR (PGS/VobSub → text, MAR-164), which is a vision
problem rather than an extraction one.

## Lane 5 — Platform Maturity
**Vision:** the deep, multi-week investments that separate a hobby project
from a server people trust with years of their media. Lower urgency than
the other lanes, but each one is a real commitment once started.

**Delivers on it:** the provider gateway, Docker/single-binary packaging,
webhooks/activity feed, HLS session lifecycle hardening, the browse query
engine, FTS5 search, metadata-editor depth, duplicate review, client-device
management phase 1, the job queue, the downloads overhaul, and user profiles
(all shipped) are the first wave. Still ahead: the theming engine (in flight),
HDR tone mapping, a public plugin SDK, managed profiles with access schedules,
per-library metadata language, alternate-title search, subtitle-provider
verification, real-time library watching, ASS subtitle burn-in, local media
assets, music depth, notifications, power/energy profiles, AirPlay, live
TV/DVR, backup/restore depth, and hardware-probe recovery.

## Release 0.1.0
0.1.0 shipped on 2026-12-03 (tag `v0.1.0`, image
`ghcr.io/mariner-hq/mariner-app:0.1.0`). The gate was the release headlines —
the SQL migration consolidation (MAR-131), the final cleanup/debt pass
(MAR-147, MAR-162; the backend half landed), the pre-release streaming
environment gate (MAR-157; the matrix artifact shipped) — alongside the
production-excellence program on the backend/reliability half. What stays for
0.2.0: the real-device validation runs, onboarding polish (MAR-166), and the
web cleanup (per-feature hooks, SearchPage dialog).
