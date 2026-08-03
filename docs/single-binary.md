# Mariner — Single-Binary Releases (MAR-040)

The "download one file, run it" deployment path — for self-hosters who
don't want Docker. This is the companion to [Docker packaging](docker.md)
(MAR-039): **the same server, two distribution models.**

| Path | ffmpeg/ffprobe | Best for |
|---|---|---|
| **Docker image** (MAR-039) | **Bundled** in the image | "Batteries included" — one command, everything works |
| **Single binary** (MAR-040) | **Required separate install** | Minimal-footprint installs; users who manage their own system packages |

This is a deliberate split, not an oversight. See
[The ffmpeg decision](#the-ffmpeg-decision-why-it-is-not-bundled) below.

---

## Getting a release

Release artifacts are versioned tarballs named
`mariner-v<VERSION>-<TARGET>.tar.gz`, e.g.:

```
mariner-v0.1.0-x86_64-unknown-linux-musl.tar.gz
```

Each tarball contains:

| Entry | Purpose |
|---|---|
| `mariner` | the server binary |
| `README.txt` | quick-start + the ffmpeg requirement |
| `LICENSE-MIT`, `LICENSE-APACHE` | the dual license — shipped with every artifact (MAR-042) |

**Verify checksums before running anything:**

```bash
curl -LO https://…/mariner-v0.1.0-x86_64-unknown-linux-musl.tar.gz
curl -LO https://…/SHA256SUMS.txt
sha256sum -c SHA256SUMS.txt
# → mariner-v0.1.0-x86_64-unknown-linux-musl.tar.gz: OK
```

Every artifact also has a sidecar `mariner-v<VERSION>-<TARGET>.tar.gz.sha256`
with its individual checksum. (GPG signing of artifacts is deferred — it
needs a release-key management decision; checksums are the v1 baseline.)

---

## The ffmpeg decision: why it is not bundled

**ffmpeg and ffprobe are a required separate install for the single-binary
path. Mariner will not start without them, and it tells you so in plain
language at startup.**

Why not vendor static ffmpeg builds? Two reasons, both deliberate:

1. **Licensing.** Mariner is dual-licensed MIT / Apache-2.0 (ADR-007,
   MAR-042). Shipping a GPL ffmpeg build in the same artifact would make the
   *bundle as a whole* GPL — incompatible with the project's licensing
   intent. Maintaining a custom LGPL-only ffmpeg build is a real, ongoing
   maintenance burden (security releases, build matrix upkeep, feature
   drift vs Debian's ffmpeg). Both are costs the project chose not to take
   on.
2. **It already exists elsewhere.** The Docker image (MAR-039) bundles
   Debian's ffmpeg — that is the "batteries included" path. The single
   binary is explicitly the "you manage your own system dependencies" path.

If you want the ffmpeg install handled for you, use the Docker image.

### Installing ffmpeg

FFmpeg publishes source only; prebuilt packages are linked from the
official [FFmpeg download page](https://ffmpeg.org/download.html)
(verified 2026-08-04 — Debian/Ubuntu/Fedora official packages, Windows
builds from gyan.dev and BtbN, static macOS builds). Most systems:

- **Debian / Ubuntu:** `sudo apt install ffmpeg` (this is the same package
  the Docker image uses, per its `Dockerfile`)
- **Any other OS:** follow the links on https://ffmpeg.org/download.html

Install ffprobe too — on Debian-family systems it ships in the same
`ffmpeg` package.

### Startup behavior

On every start, Mariner checks that `ffmpeg` and `ffprobe` resolve on
`PATH` (`mariner_core::external`). If either is missing it prints a
plain-language banner naming the missing tools and the install options,
then exits non-zero — instead of panicking or failing cryptically on the
first probe/transcode/subtitle request. Both tools are required because
probing (MAR-021), software transcoding (MAR-028/029), subtitles
(MAR-030), and HLS (MAR-031) all depend on them.

---

## Supported targets

The release pipeline (`scripts/release.sh`) builds per target. The v1
matrix:

| Target | Type | Notes |
|---|---|---|
| `x86_64-unknown-linux-musl` | **static** (true single-file) | primary target — zero runtime lib deps on the Rust side |
| `aarch64-unknown-linux-musl` | **static** | ARM64 (Raspberry Pi 4/5, etc.) — needs a cross toolchain (see below) |
| `x86_64-unknown-linux-gnu` | dynamic | the host build; same target the Docker image uses |
| `x86_64-apple-darwin` / `aarch64-apple-darwin` | macOS | build on a macOS host (`--targets`); musl does not apply |

The musl builds are statically linked on the Rust side (SQLite included)
— the binary itself needs no system libs. They still need ffmpeg/ffprobe
installed, per the decision above.

## Building a release

```bash
# Host target + the Linux musl matrix, smoke-tested, checksummed:
bash scripts/release.sh

# A specific version / targets:
bash scripts/release.sh --version 0.2.0 --targets x86_64-unknown-linux-musl

# Skip the host smoke tests / release-notes step (CI or iteration):
bash scripts/release.sh --skip-smoke --skip-notes
```

What the script does:

1. Reads the version from `crates/mariner/Cargo.toml` (single source of
   truth) unless `--version` overrides it.
2. Builds each requested target (auto-`rustup target add` for non-host
   targets).
3. Packages `dist/mariner-v<VERSION>-<TARGET>.tar.gz` (binary + licenses +
   README.txt).
4. **Smoke-tests the host build by actually running it**: serves
   `/api/v1/health`, scans a fixture library with `mariner-bench` (the
   same core scanner, release profile), and verifies the missing-ffmpeg
   startup error fires cleanly.
5. Writes `dist/RELEASE_NOTES.md` (git log since the last tag) and
   `dist/SHA256SUMS.txt` + per-artifact `.sha256`.

### Prerequisites per target

| Target | Rust std | C toolchain |
|---|---|---|
| host gnu | already installed | system gcc (usually present) |
| `*-musl` | `rustup target add <t>` (script does it) | **`musl-gcc`** (Debian/Ubuntu `musl-tools`) **or `cross`** (`cargo install cross`, Docker-based — recommended for `aarch64`) |

Targets whose toolchain is missing are **skipped with a clear warning**,
not silently misbuilt. On this dev machine (x86_64 Linux, no musl
toolchain), the pipeline produced and smoke-tested the host gnu build and
skipped the two musl targets with the install hint.

`cargo build --release --target <t> --bin mariner` is all a target needs
in terms of Rust-side setup; the C compiler requirement comes from
SQLite, which is compiled in from source (`libsqlite3-sys` bundled).

---

## Running the single binary

```bash
# ffmpeg/ffprobe must be on PATH (see above)
./mariner                      # uses ./mariner.toml if present, else defaults
./mariner /path/to/mariner.toml
# config also via MARINER_* env vars — see crates/core/src/config.rs
```

Same first-run flow as every other path: migrations run automatically,
then `POST /api/v1/auth/register` creates the admin account.

---

## Current limits (v1, documented)

- **No auto-update.** Updating = download the new tarball, verify
  checksums, swap the binary. (Deferred — see `.agents/tasks.md`.)
- **No package-manager distribution** (apt/homebrew/…). Possible future
  task if pursued.
- **No ARM-vendored ffmpeg here** — the ARM64 *binary* is supported, but
  ffmpeg on an ARM host is still your install (same licensing rationale).
- **Signing**: SHA-256 checksums only in v1; GPG signing needs a
  release-key decision.
