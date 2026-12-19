---
id: 029
title: "Release & packaging -- two deliberate distribution paths"
status: amended
area: release
date: 2026-10-04
enforced_by:
  - scripts/adr/guards/adr-029.sh
---

# ADR-029: Release & packaging -- two deliberate distribution paths

## Rule

Mariner ships through **two distribution paths, deliberately split by who
supplies the external binaries** (ffmpeg/ffprobe):

| Path | ffmpeg/ffprobe | Since |
|---|---|---|
| Docker image (`Dockerfile`, `docs/packaging.md`) | **Bundled** -- Debian's `ffmpeg` package | MAR-039 |
| Single binary (`scripts/release.sh`, `docs/packaging.md`) | **Required separate install** -- never vendored | MAR-040 |

### Decisions

1. **ffmpeg/ffprobe are never vendored into the single-binary artifact.**
   A GPL ffmpeg build would make the bundle-as-a-whole GPL, incompatible
   with the MIT/Apache-2.0 dual license (ADR-007); a custom LGPL-only
   ffmpeg build is a permanent maintenance cost. The Docker image is the
   only "batteries included" path. This is a deliberate split, not an
   oversight.
2. **Missing ffmpeg/ffprobe is a startup failure, not a runtime mystery.**
   The binary checks PATH before serving (`mariner_core::external`,
   MAR-040) and exits with a plain-language banner. No panics, no cryptic
   subprocess errors.
3. **musl static linking where the target supports it** -- the Rust side
   (SQLite included) is a true zero-dependency static binary on
   `*-linux-musl` targets; that never covers ffmpeg (decision 1).
4. **Every release is produced only by `scripts/release.sh`** -- invoked
   directly locally or per target by the `publish.yml` native-runner binary
   matrix; versioned artifacts (`mariner-v<V>-<T>.tar.gz`), licenses in every
   tarball, SHA-256 checksums (`SHA256SUMS.txt` + per-artifact `.sha256`),
   release notes from git history, and host smoke tests that actually run the
   binary (serve `/api/v1/health` + scan). Artifacts are gitignored
   (`dist/`) and excluded from the Docker build context (`.dockerignore`).
5. **Artifact signing**: SHA-256 checksums are the baseline. Published images
   and the SBOM/release files are signed with Sigstore cosign **keyless**
   (GitHub OIDC) — no long-lived key to create or rotate; GPG signing would
   only follow a release-key decision, and none exists. See ADR-104.

### Implications for future tasks

- A feature that shells out to an external binary (ffmpeg, ffprobe, or
  anything new) MUST treat it as required-but-unbundled: resolved from
  `PATH` at runtime, a clean error path when missing, documented as a
  separate install in `docs/packaging.md`,
  and present in the Docker image.
- New *mandatory* external tools must be added to
  `mariner_core::external::REQUIRED_EXTERNAL_TOOLS` so the startup check
  covers them.
- Any deployment-affecting change (ports, proxies, volumes, config
  surface) must land in BOTH deployment docs -- a fix in one path alone is
  incomplete.
- Standing non-goals unless a future ADR overrides them: no vendored
  ffmpeg, no auto-update mechanism, no apt/homebrew/package-manager
  distribution.

## Enforcement

- `scripts/adr/guards/adr-029.sh` — enforces this decision.
