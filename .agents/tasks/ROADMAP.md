# Mariner Roadmap

> Five lanes, each describing what the lane is *for* and which features —
> shipped or planned — are the concrete attraction that delivers on it.
> See `TASKS.md` for headline implementation items and `COMPLETED.md` for
> what's already shipped.

## Lane 1 — Table Stakes
**Vision:** Mariner should never lose a comparison to Jellyfin/Plex on
basic competence. This lane isn't where anyone falls in love with Mariner —
it's where nobody has a reason to leave.

**Delivers on it:** the full scanning/metadata/playback foundation
(scanner, TMDb/TVDb/MusicBrainz, NFO import, direct play, software and
hardware transcoding, subtitle tracks, HLS ABR, trickplay, offline
downloads, resume, smart playlists — all shipped) plus the remaining
polish layer still ahead: skip intro/credits, backup/restore, per-profile
subtitle memory, scheduled jobs, multi-language UI, a real one-click setup
wizard, watch-time stats, an import wizard from the incumbents, bulk
metadata edit, duplicate detection, and onboarding.

## Lane 2 — Trust & Transparency
**Vision:** Mariner tells you the truth about what it's doing, instead of
hiding behind a spinner or a black box. This is the lane that earns
technical users' confidence and, done right, becomes invisible for
everyone else.

**Delivers on it:** open source licensing and public API docs (shipped),
technical-info depth that shows real profile/codec/color data instead of
hiding it (shipped), and an honest steady-state memory audit backing the
resource-floor claim (shipped). Still ahead: transcode-reason transparency
(why this file is transcoding, not just that it is), metadata
match-confidence surfaced instead of silently guessing, a live transcode
dashboard, and 2FA. The design bar for everything still ahead: this
information should be available, never mandatory reading.

## Lane 3 — Together
**Vision:** Watching together should feel as easy as it does on the
platforms that get sued for making it easy the wrong way — Mariner gets
there by syncing playback and access, never by sharing files across
accounts. This is the social layer that doesn't put the project at legal
risk.

**Delivers on it:** auth, multi-user roles, parental controls, remote
access, and time-limited guest sharing tokens (all shipped) already form
the access-control backbone. Still ahead: server-authoritative party mode
— the anchor feature of this lane, letting a household or a friend group
watch in sync without anyone's files leaving their own server — plus a
zero-setup guest landing page, a one-button "share my server" invite flow,
household presence, and device handoff (QR pairing, send-to-TV,
Chromecast).

## Lane 4 — AI Vision
**Vision:** the one lane a centralized platform structurally cannot
copy. Everything here runs on-device, on one household's actual life, with
nothing to sell and nowhere for the data to go — that constraint is the
product, not a limitation of it. Nothing has shipped here yet; it's the
lane most worth front-loading ambition into rather than treating as a
gated afterthought.

**Delivers on it (all still ahead):** a decide-don't-recommend autoplay
that knows the household's rhythms well enough to just start the right
thing, with one honest line of reasoning shown instead of an endless
browsing screen; a living archive of people — on-device face recognition
turning the home-video library into browsable people and moments instead
of folders, something no cloud platform could sincerely ask permission
for; and a weekly digest with an actual voice — a small local model,
styled and specific, that reads like a note from someone who knows the
household instead of an algorithmic row; and on-device bitmap-subtitle OCR
(PGS/VobSub → text), split out of the subtitle ecosystem (MAR-158) because it
is a vision problem, not an extraction one.

## Lane 5 — Platform Maturity
**Vision:** the deep, multi-week investments that separate a hobby project
from a server people trust with years of their media. Lower urgency than
the other lanes, but each one is a real commitment once started.

**Delivers on it:** the provider gateway, Docker/single-binary packaging,
webhooks/activity feed, and HLS session lifecycle hardening (all shipped)
are the first wave. Still ahead: HDR tone mapping, a public plugin SDK,
managed profiles with access schedules, a deeper metadata editor, a real
subtitle ecosystem, real-time library watching, full-text search, music
depth, notifications, live TV/DVR, AirPlay, and ASS subtitle burn-in (MAR-159).

## Release Prep
0.1.0 is gated on consolidating the SQL migration history — everything
else in this file is roadmap, this one line is the actual release blocker.
