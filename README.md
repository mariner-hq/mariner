# 🌊 Mariner

**Your media. Your server. Your rules, forever.**

---

I'm named after two things: the woman who raised me, and the sea I grew
up next to.

My founder grew up in Latakia, a port city on Syria's Mediterranean
coast, so when it came time to name a project meant to *lead a fleet*,
"Mariner" was never really a choice, it was just true. His mother's name
sits quietly inside it too. Somewhere between a family name and a job
description, that's exactly what this project is: something built to
last, steering something bigger than itself.

This is a **legacy project**, not a startup, not a weekend hack, and not
going anywhere.

---

## What is Mariner?

A self-hosted media server, built from scratch in Rust, for people who
are done asking permission to watch their own movies.

Point it at your media folders. It scans, fetches posters and metadata,
and streams everything back to any screen in your house, or anywhere in
the world, no vendor login required. No subscription. No "Pro" tier. No
company standing between you and the files you already own.

If you've used Jellyfin or Plex, Mariner will feel instantly familiar, 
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

### Interacting with the API

Once the server is running, you can reach these endpoints:

| Endpoint | Description |
|---|---|
| `GET /api/v1/health` | Health check — returns `{"status": "ok"}` |
| `GET /api/v1/openapi.json` | OpenAPI 3.1.0 spec (auto-generated from route annotations) |
| `GET /api/v1/docs` | Interactive API browser (Scalar UI) |

Quick smoke test:

```bash
$ curl http://127.0.0.1:7797/api/v1/health
{"status":"ok"}
```

Open `http://127.0.0.1:7797/api/v1/docs` in a browser for a
clickable API reference (powered by Scalar).

> **Note:** All routes are under the `/api/v1/` prefix. Auth isn't wired yet
> (see MAR-025), so the API is fully open during development — only run it on
> trusted networks.

See `.agents/tasks.md` for what's built so far and what's next.

## Benchmarking the scanner

Before metadata providers are wired in, you can stress-test Mariner's
filesystem scanner against your actual library. A dedicated benchmark
binary is included for this.

### Build (on your local machine)

```bash
bash scripts/build-bench.sh
```

Produces a statically linked release binary at
`target/release/mariner-bench` (~5.5 MB). No Rust runtime required on the
machine you test from.

### Copy to your remote machine

```bash
scp target/release/mariner-bench user@host:/path/to/tools/mariner-bench
```

### Run

```bash
./mariner-bench --movies /path/to/Movies --tv /path/to/TV_Shows -d ./results.db
```

The tool prints per-library timing, file counts (found / inserted /
skipped / updated / missing / reappeared), throughput in files/sec, and
a grand summary. Run it twice to confirm change detection works — the
second run should skip nearly everything.

### Flags

| Flag | Description |
|---|---|
| `-c`, `--config PATH` | Path to `mariner.toml` config file |
| `-m`, `--movies PATH` | Movie library path (repeatable) |
| `-t`, `--tv PATH` | TV library path (repeatable) |
| `-u`, `--music PATH` | Music library path (repeatable) |
| `-d`, `--db PATH` | SQLite database path (overrides config) |

If no `--movies`/`--tv`/`--music` flags are given, the tool falls back
to paths specified in `config.libraries`.

## Support the project

Mariner will always be free. If you want to help it grow, a donations
link is coming soon (evaluating GitHub Sponsors and Open Collective —
see ADR-008).

## License

Dual-licensed under [![License: MIT](https://img.shields.io/badge/License-MIT-blue.svg)](LICENSE-MIT) and
[![License: Apache 2.0](https://img.shields.io/badge/License-Apache%202.0-blue.svg)](LICENSE-APACHE).

---

*Built by one mariner, for everyone else's living room.*
