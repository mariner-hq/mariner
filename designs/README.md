# Mariner — Design Prompts

Everything the designer needs to produce UI for Mariner, in the form of
**image prompts** (built for Google Stitch and similar tools). One prompt per
screen / component / state — copy it in, get a sketch back.

## How this directory is organized

```
designs/
  README.md            -- this index + inventory
  design-system.md     -- canonical design language & UI spec (merged v1: tokens + decisions)
  screens/             -- one folder per screen: code.html (portable markup) + screen.png
  sketches/            -- one markdown file per user-flow area
    00-design-context.md                      -- shared identity + conventions (read first)
    01-auth-and-first-run.md
    02-app-shell-and-navigation.md
    03-home-screen.md
    04-library-and-browse.md
    05-item-detail.md
    06-search.md
    07-video-player.md
    08-collections-playlists-favorites.md
    09-activity-feed.md
    10-admin-users-and-parental.md
    11-admin-libraries-scanning-storage.md
    12-admin-settings-webhooks-devices.md
    13-guest-sharing-and-requests.md
    14-downloads-and-offline.md
    15-onboarding-and-meta-pages.md
    16-error-states-and-accessibility.md
    17-real-time-party-and-remote.md
```

**Prompt anatomy** — each prompt entry is deliberately light:

```
P<file>.<n> — <name>
Prompt:    <2–4 sentence visual description, paste-ready>
Covers:    <which state / user / device this image represents>
Key elements: <2–4 bullets — only the non-negotiables>
```

Don't expand the prompts with pixel specs, font names, or color hexes — that
creates tension with the design work. If a screen needs extra constraints,
they belong in the "Key elements" bullets, still short.

## Full inventory — every UI surface

Legend: **✅ backend shipped** (the API exists; the UI is the missing piece) ·
**🚧 planned** (feature is in the task backlog; design can run ahead of it).

| # | Area | Prompts | Backend |
|---|------|---------|---------|
| — | **Design language & UI spec** (`design-system.md`) | — | — |
| 00 | Design context (identity + conventions) | — | — |
| 01 | Auth & first run (login, register, OIDC, PIN gate, session expiry) | P1.1–P1.6 | ✅ |
| 02 | App shell & navigation (top bar, rail, profile switch, kid/grandparent mode, mobile) | P2.1–P2.5 | ✅ / 🚧 |
| 03 | Home screen (rows, continue-watching, empty, shuffle, digest, custom rows) | P3.1–P3.8 | ✅ / 🚧 |
| 04 | Library & browse (grids, cards, filters, genre/person/shows/music, calendar, public page, live TV) | P4.1–P4.10 | ✅ / 🚧 |
| 05 | Item detail (movie/TV/episode/album/artist, match confidence, rematch, overrides, bulk edit) | P5.1–P5.9 | ✅ / 🚧 |
| 06 | Search (bar, results, filters, empty) | P6.1–P6.4 | ✅ |
| 07 | Video player (chrome, resume, trickplay, subtitles, quality/transcode, skip, chapters, end card, cast, errors) | P7.1–P7.12 | ✅ / 🚧 |
| 08 | Collections, smart playlists, favorites | P8.1–P8.7 | ✅ |
| 09 | Activity feed & presence | P9.1–P9.3 | ✅ / 🚧 |
| 10 | Admin — users & parental controls | P10.1–P10.5 | ✅ / 🚧 |
| 11 | Admin — libraries, scanning, storage (scan, schedule, health, backup, import, duplicates, migrate) | P11.1–P11.9 | 🚧 |
| 12 | Admin — settings, webhooks, devices | P12.1–P12.8 | ✅ / 🚧 |
| 13 | Guest sharing & requests (tokens, guest landing, request inbox, invites) | P13.1–P13.7 | ✅ / 🚧 |
| 14 | Downloads & offline | P14.1–P14.3 | ✅ |
| 15 | Onboarding & meta pages (setup wizard, guided tour, donations, changelog) | P15.1–P15.7 | 🚧 |
| 16 | Error states & accessibility (404/403/500, offline, plain-language errors, i18n, grandparent) | P16.1–P16.7 | ✅ / 🚧 |
| 17 | Real-time, party mode & remote (watch-together, QR pairing, gesture remote) | P17.1–P17.5 | 🚧 |

**Do-first ordering** (what the app needs to become usable, per MAR-074
deferred follow-ups): 01 auth → 02 shell → 04 library grid → 05 item detail →
06 search → 07 player (direct play → subtitles → trickplay → quality) →
03 home (continue-watching row) → 09 activity feed → 08 collections/playlists
→ 10/11/12 admin → 13 guest sharing → 14 downloads → 15 onboarding → 16/17.

## Source of truth

Prompts are derived from the product docs, the shipped API surface (router
table in `.agents/context.md`, OpenAPI spec at `openapi/spec.json`), the
feature deep-dives (`docs/features/`), and the task backlog
(`.agents/tasks.md`, MAR-045 → MAR-100). The backend status column reflects
what exists today; when a 🚧 feature ships, its prompts move to ✅ without
redesigning.
