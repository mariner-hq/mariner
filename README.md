<p align="center">
  <img src="web/src/components/mariner-logo/logo.svg" alt="Mariner Logo" width="400" />
</p>

<h2 align="center">Your media. Your server. Your rules, forever.</h2>


I named this project after two things: the woman who raised me, and the
sea I grew up next to.

I grew up in Latakia, a port city on Syria's Mediterranean coast, so
when it came time to name a project meant to *lead a fleet*, "Mariner"
was never really a choice, it was just true. My mother's name sits
quietly inside it too. This is a project built to last, steering
something bigger than itself.

This is a **legacy project**, not a startup, not a weekend hack, and is here to stay.

---

## What is Mariner?

A self-hosted media server, built from scratch in Rust, for people who
are done asking permission to watch their own movies.

Point it at your media folders. It scans, fetches posters and metadata,
and streams everything back to any screen in your house, or anywhere in
the world, no vendor login required. No subscription. No "Pro" tier. No
company standing between you and the files you already own.

If you've used Jellyfin or Plex, Mariner will feel instantly familiar --
that's on purpose. What's different is what's under the hood: Mariner
is built to be small, fast, and honest about what it costs to run.

## Why it exists

Because somewhere along the way, "streaming your own media" started
requiring a subscription again. Mariner is a bet that it shouldn't have
to, that a self-hosted media server can be fast, beautiful, genuinely
free, and still get better every year, funded by the people who use it
instead of the people who'd like to sell them something.

## What makes it different

- **Genuinely lightweight.** Written in Rust, not a managed runtime,
  built to idle at a fraction of the memory footprint you're used to,
  and to scan a library in seconds, not minutes.
- **No paywall, ever.** Every feature, always free. If Mariner earns its
  keep, it's through donations from people who want to see it grow, never
  by holding a feature hostage.
- **Fully open source.** No source-available fine print, no "free tier."
  Read it, fork it, ship it.
- **Built to actually compete**, not just to exist, the goal is full
  feature parity with the media servers you already know, not a
  proof-of-concept that stalls at "interesting side project."

## Getting started

### Prerequisites

- Rust stable toolchain
- A media library somewhere on disk

### Build and run

```bash
git clone <repo-url>
cd mariner
cargo build --workspace
```

Before starting the server, copy the example config and customise it:

```bash
cp mariner.toml.example mariner.toml
# Edit mariner.toml with your library paths, API keys, etc.
```

Then start Mariner:

```bash
cargo run --bin mariner
```

The server binds to the address and port configured in `mariner.toml`
(default: `127.0.0.1:7797`).

### First-run setup

On first start, Mariner has no users. Create the admin account:

```bash
curl -X POST http://127.0.0.1:7797/api/v1/auth/register \
  -H "Content-Type: application/json" \
  -d '{"username": "admin", "password": "your-secure-password", "display_name": "Admin"}'
```

This endpoint only works once -- after the first admin exists, further
user creation is gated behind an admin session (POST `/api/v1/users`).
The response includes a session token and sets a cookie -- use either for
subsequent requests.

Then open `http://localhost:7797/` in a browser -- the built-in web UI
is served at `/`. On a fresh server the login screen routes
straight to first-run admin registration (display name, username,
password); once an admin exists, sign in with those credentials. The
first-run setup wizard then walks you through the library on-ramp:
it detects your media folders, creates a library per folder,
scans them with live progress, and lands you on the home screen, no
manual API calls needed. On first landing a self-contained guided tour walks
through browsing, search, navigation, and your profile using built-in
illustrations (so it works even before your library has content); replay it
any time from the help (compass) button in the top bar.
(Building from source? `cd web && pnpm install && pnpm run build` once so
the binary has assets to serve; the dev workflow is `pnpm run dev` for
hot reload.)

Login for existing accounts:

```bash
curl -X POST http://127.0.0.1:7797/api/v1/auth/login \
  -H "Content-Type: application/json" \
  -d '{"username": "admin", "password": "your-secure-password"}'
```

### OpenID Connect (SSO)

Mariner supports single sign-on via any standard OIDC provider (Google,
Authentik, Keycloak, Authelia, etc.). Uncomment and fill in the `[oidc]`
section in `mariner.toml`:

```toml
[oidc]
issuer_url = "https://accounts.google.com"
client_id = "your-client-id.apps.googleusercontent.com"
client_secret = "GOCSPX-your-secret"
redirect_uri = "http://localhost:7797/api/v1/auth/oidc/callback"
auto_provision = true
```

With OIDC configured, `GET /api/v1/auth/oidc/login` redirects users to
the IdP. On first login, a standard Mariner account is created
automatically (`auto_provision = true`). Password and OIDC login coexist
-- users can authenticate via either path.

### Deploying for real

Two distribution paths, one server:

- **Docker** -- one image, ffmpeg bundled, GPU passthrough optional.
- **Single binary** -- static tarball, ffmpeg is your install.

Install guide (config, volumes, hardware transcoding):
→ **[the Docker guide](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/docker.md)**

Release engineering (builds, checksums, SBOMs, keyless signatures, the
ffmpeg licensing decision):
→ **[packaging.md](docs/packaging.md)**

Need it reachable outside your network? Reverse proxy (Caddy/nginx/
Traefik), Cloudflare Tunnel, or direct TLS:
→ **[the remote access guide](https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/remote-access.md)**

### Interacting with the API

Once the server is running:

| Endpoint | Description |
|---|---|
| `GET /api/v1/health` | Health check -- returns `{"status": "ok"}` |
| `GET /api/v1/metrics` | Prometheus exposition (admin session required) |
| `GET /api/v1/openapi.json` | OpenAPI 3.1.0 spec (auto-generated from route annotations) |
| `GET /api/v1/docs` | Interactive API browser (Scalar UI) |

Resource families (full route list in the OpenAPI spec): auth / me
(self-service profile, preferences, password, watch stats, own devices) /
users (registration, login, profiles + personas, parental controls, OIDC),
libraries / items,
genres / people, search, collections, favorites, smart-playlists,
shows / seasons, artists / albums, metadata overrides, technical-info,
playback (resume, continue-watching), enrichment, guest sharing
(`/api/v1/share/{token}/…`), real-time events (SSE stream,
activity feed, webhooks), and the **admin API** (server info + storage,
sessions, runtime settings, backups, duplicates, media health, scan
schedules, per-user watch stats, admin downloads, webhook tests, appearance
themes, all admin-only).

Appearance is theme-driven: one package controls colour, type, density,
navigation, and layout. Built-ins include Mariner Dark, Mariner Light, Kid,
Grandparent, High Contrast, Turtle, Midnight Cinema, Vaporwave, Forest, and
Paper; admins can import and activate packages at `/admin/appearance`. Every
user can choose their own theme from their profile (the system default and
persona packs are the fallbacks).

Quick smoke test:

```bash
$ curl http://127.0.0.1:7797/api/v1/health
{"status":"ok"}
```

> **Note:** Content endpoints require authentication -- requests without a
> valid session get 401. Register the first admin (see First-run setup
> above) or configure OIDC to get started. The one exception is guest
> sharing: `GET /api/v1/share/{token}/…` routes validate the share token
> itself and serve exactly the token's scope, one library, one item, or the
> whole server ("share my server", with a one-button invite + QR in the admin
> panel). Guests get read/stream plus adaptive HLS playback, no account, and
> no per-user state.

**Building a client?** Read the full walkthrough (auth, pagination,
browsing, streaming, versioning stance):
→ **[the API overview](https://github.com/mariner-hq/mariner-docs/blob/main/docs/reference/api.md)**

## Admin dashboard

Sign in as the admin and open `/admin`, every admin destination is a
real, server-backed screen: user management + watch stats, library
cards + scan schedules, storage usage, database backups (with
restore-on-next-boot), duplicate review (identity-first detection with one
persisted resolve action, acknowledge or remove selected members, files
untouched, and a subtle undo list), media health, signed-in
devices (revoke per device), a scheduled-tasks page, a live job-queue page (scans, cache
cleanup, and maintenance with a run-history view), offline downloads
(instant original-file save plus a queued prepared copy with live progress,
GPU encoding when available, and cancel/retry), active
sessions (per-session revoke), webhooks (with test delivery), and a
settings page that edits the live configuration (a card grid running
Server → Session → Sign-in → Hardware → Playback → Streaming → Enrichment →
Downloads → Images → Logging → Events, with a search box, value source
badges, per-card save/reset, one-click "end all other sessions", and a
"Restart required" badge in the card footer that appears only after you save
that option). A header switch toggles a non-technical view
(`/admin/settings/simple`) with plain-language sections, server name,
progress-bar pictures, hardware acceleration, and friendly day-based inputs
for downloads, sign-in, and activity history, and every field's explainer
copy (both views) lives in a hover tooltip next to its label rather than
under the field. Hardware acceleration across HLS encoding and trickplay is
one unified Hardware card: separate encoding and decoding toggles, each with
a driver dropdown listing the GPUs Mariner detects by name and availability
(the device index is resolved automatically; applied on restart). Features
that aren't built yet
(import, server sync, requests, bandwidth/power) show an honest "not
available in this build" panel instead of fake data. Deep-dive:
→ **[the admin guide](https://github.com/mariner-hq/mariner-docs/blob/main/docs/features/admin.md)**

## Web app

The browser UI is a real, server-backed experience: browse libraries,
search, item/show/season pages, collections, favorites, and saved smart
playlists (a nested AND/OR rule builder with a live match count), activity feed,
a self-service profile (name, built-in avatar, playback/subtitle preferences,
password, and your own device list), and a full-screen video player, it plays your files directly when the
browser can handle them and adaptively streams (HLS with auto quality
selection) otherwise, with subtitle track switching, a manual subtitle
sync offset, seek-bar previews drawn from trickplay thumbnails,
resume-from-where-you-left-off, a "next up" card that rolls straight
into the next episode (with a configurable finish action when a movie or the
final episode ends), browsable embedded chapters with jump-to-chapter, a
plain-language "why is this transcoding?" disclosure and a per-item playback
badge, and a Skip Intro/Skip Credits pill over real
markers (embedded chapters, cross-episode audio analysis, or manual
admin overrides, never a guess) with a 5 s auto-dismiss countdown and
a credits heads-up 30 s before the outro. Every listing, a library, a
genre, a person's credits, a collection, favorites, or the people index,
shares one toolbar: multi-key sorting (title, date added, last updated,
release date, rating, popularity, runtime, size, episode/season counts,
next air date, and credit count on the people index, each with a
direction and stable tiebreakers), compound filters that combine (kind,
genre, year, rating, content rating, company, network, original language,
country), removable filter chips plus "clear all", and a grid/list view.
The whole query lives in the URL as one readable param per clause
(`?genre_in=<id>&year_gte=2010&sort=rating_desc`), so any filtered listing
is shareable and hand-editable, and the URL accepts the full engine
vocabulary (library, person, runtime, release date, watched, added within
days, title) even where the filter sheet does not offer a control yet. Search is a
`Cmd/Ctrl+K` command palette over the same library. Genre cards show a
representative poster, and a person's credit count counts distinct titles
(actor + director + writer on one movie is one credit). The home screen keeps track of
what you're watching: continue-watching for in-progress titles, plus an
"up next" row offering the next episode after the furthest one you
finished (it stays hidden until you finish something). Watch together (party mode)
is live too: start a session from an item page or the player, gather in
the lobby, and everyone rides one server-authoritative timeline, play,
pause, and seek sync the room (drift-corrected), with the shared HLS
session doing the transcoding once per household. Surfaces that aren't
into the next episode, and a Skip Intro/Skip Credits pill over real
markers (embedded chapters, cross-episode audio analysis, or manual
admin overrides, never a guess) with a 5 s auto-dismiss countdown and
a credits heads-up 30 s before the outro. Watch together (party mode)
is live too: start a session from an item page or the player, gather in
the lobby, and everyone rides one server-authoritative timeline, play,
pause, and seek sync the room (drift-corrected), with the shared HLS
session doing the transcoding once per household. Surfaces that aren't
wired yet (cast to devices) stay hidden rather than showing
fake controls.

## Benchmarking

Mariner includes a dedicated benchmark harness (`mariner-bench`) that
measures real scan and enrichment throughput -- no mocking, point it at
your actual library. Recorded results, methodology, and the CLI
reference:
→ **[docs/benchmarks.md](docs/benchmarks.md)**

## Documentation

User guides live in **[mariner-docs](https://github.com/mariner-hq/mariner-docs)**: installation, configuration, remote access, features, API reference, and roadmap.

Engineering docs live in **[docs/README.md](docs/README.md)**: architecture, testing, benchmarks, chaos testing, security, and packaging.

## Support the project

Mariner will always be free. If you want to help it grow, a donations
link is coming soon.

## Contributing

Mariner is a single-maintainer project opening up to outside
contributions. If you want to help, read
**[CONTRIBUTING.md](CONTRIBUTING.md)** first. It covers the licensing
posture (dual MIT/Apache-2.0, no CLA), the ADR process, the mandatory
tests convention, and the doc-sync rules that keep this project honest.
Please also read our **[Code of Conduct](CODE_OF_CONDUCT.md)**.

## Credits & attribution

Metadata, artwork, and subtitles come from third-party sources. The provider
notices and links are reproduced in **[NOTICE](NOTICE)** and in the in-app
**About & Credits** page at `/about`.

## License

Dual-licensed under [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE-MIT) and
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE-APACHE).

---

*Built by one mariner, for the rest of us.*
