# 🌊 Mariner

**Your media. Your server. Your rules, forever.**

---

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

### Docker

Mariner ships as a single Docker image (multi-stage build -- Rust build
stage, slim Debian runtime). The image bundles **ffmpeg/ffprobe** (the
external binaries Mariner shells out to for probing, transcoding,
subtitles, and HLS) and runs as a non-root user.

```bash
# Build
docker build -t mariner .

# Run -- config comes from MARINER_* env vars, media read-only, data persisted
docker run -d \
  --name mariner \
  -p 7797:7797 \
  -e MARINER_SERVER__BIND_ADDRESS=0.0.0.0 \
  -e "MARINER_LIBRARIES=/media/movies;/media/tv" \
  -v /path/to/your/media:/media:ro \
  -v mariner-data:/app/data \
  mariner
```

A ready-to-edit `docker-compose.yml` is included in the repo -- it wires
ports, media + data volumes, JSON logs, and the Docker bridge gateway
`trusted_proxies` value, with a commented GPU block for hardware
transcoding (NVENC, requires the NVIDIA Container Toolkit).

```bash
docker compose up -d
```

Full deployment guide (volumes, config surface, GPU passthrough, image
size): → **[docs/docker.md](docs/docker.md)**

### Single binary (no Docker)

Prefer one file over containers? Release builds ship as statically-linked
binaries per target (`mariner-v<VERSION>-<TARGET>.tar.gz` + SHA-256
checksums). **One requirement:** ffmpeg and ffprobe are a required
separate install on this path -- they are deliberately not bundled (a GPL
ffmpeg build would be incompatible with Mariner's MIT/Apache-2.0 dual
license; the Docker image is the batteries-included path). The server
refuses to start without them, with a plain-language message.

```bash
tar xzf mariner-v0.1.0-x86_64-unknown-linux-musl.tar.gz
./mariner /path/to/mariner.toml
```

Build releases yourself with `bash scripts/release.sh` (builds, packages,
smoke-tests, release notes, checksums). Full guide:
→ **[docs/single-binary.md](docs/single-binary.md)**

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

### Interacting with the API

Once the server is running, you can reach these endpoints:

| Endpoint | Description |
|---|---|
| `GET /api/v1/health` | Health check -- returns `{"status": "ok"}` |
| `GET /api/v1/openapi.json` | OpenAPI 3.1.0 spec (auto-generated from route annotations) |
| `GET /api/v1/docs` | Interactive API browser (Scalar UI) |

Resource families (full route list in the OpenAPI spec):

- **auth / users** -- first-run admin registration, login/logout, user CRUD, per-user library grants, parental controls (per-user max content rating, PIN override with brute-force lockout), OIDC SSO
- **libraries / items** -- library listing, paginated items, item detail
- **genres / people** -- genre and cast/crew browsing with item counts
- **search** -- title substring search across all libraries
- **collections** -- curated, ordered item groups (full CRUD + membership)
- **favorites** -- per-user watchlist (add/remove/list)
- **smart-playlists** -- rule-based saved queries evaluated at read time
- **shows / seasons** -- TV browse: shows → seasons → episodes
- **artists / albums** -- music browse: artists → albums → tracks
- **metadata** -- manual metadata overrides on top of provider values
- **technical-info** -- probed container/codec/track data per item
- **playback** -- resume positions, continue-watching, next-up
- **enrichment** -- trigger single-item metadata enrichment
- **share-tokens / share** -- guest sharing (MAR-036): admins issue
  time-limited share tokens scoped to one library or one item; guests read
  and stream exactly the shared scope via `/api/v1/share/{token}/…`
  (the only unauthenticated content routes -- the token itself is the
  credential)
- **events / webhooks** -- real-time domain-event stream over SSE
  (`GET /api/v1/events`), the persisted activity feed
  (`GET /api/v1/activity-feed`), and admin-managed webhook destinations
  (`POST/GET/DELETE /api/v1/webhooks`) (MAR-048)

Quick smoke test:

```bash
$ curl http://127.0.0.1:7797/api/v1/health
{"status":"ok"}
```

Open `http://127.0.0.1:7797/api/v1/docs` in a browser for a
clickable API reference (powered by Scalar).

> **Note:** Content endpoints require authentication -- requests without a
> valid session get 401. Register the first admin (see First-run setup
> above) or configure OIDC to get started. The one exception is guest
> sharing (MAR-036): `GET /api/v1/share/{token}/…` routes validate the
> share token itself (unknown/expired/revoked → 401) and serve exactly the
> token's scope.

**Building a client?** Open `http://127.0.0.1:7797/api/v1/docs` for an
interactive API browser (Scalar UI), or read the getting-started guide:
→ **[docs/api-getting-started.md](docs/api-getting-started.md)**

### Remote access

Mariner supports remote access via reverse proxy (nginx, Caddy, Traefik)
or Cloudflare Tunnel -- no built-in relay service required.  Pick the path
that matches your network:

→ **[docs/remote-access.md](docs/remote-access.md)**

See the project task board for what's built so far and what's next.

## Benchmarking

Mariner includes a dedicated benchmark harness for both the filesystem
scanner and the metadata enrichment pipeline (MAR-024). It measures
real-world throughput without mocking -- point it at your actual library.

```bash
# Build
cargo build --release --bin mariner-bench

# Scanner only (cold start)
./mariner-bench --movies /path/to/Movies --tv /path/to/TV_Shows -d ./results.db

# Scanner + enrichment (stub mode -- pipeline overhead, zero network)
./mariner-bench --movies /path/to/Movies -d ./results.db --enrich

# Scanner + enrichment (live -- real TMDb/TVDb/MusicBrainz, needs config)
./mariner-bench --movies /path/to/Movies -d ./results.db --enrich --live
```

Run it twice to confirm change detection works -- the second run should
skip nearly everything. Enrichment mode prints live progress during the
run via domain events.

Full documentation, flags reference, recorded runs, and methodology:
→ **[docs/benchmarks.md](docs/benchmarks.md)**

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

## License

Dual-licensed under [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE-MIT) and
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE-APACHE).

---

*Built by one mariner, for the rest of us.*
