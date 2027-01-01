# syntax=docker/dockerfile:1
#
# Mariner — multi-stage Docker image (MAR-039).
#
# Design decisions:
#   • One image, no variant matrix — software transcoding always available,
#     hardware transcoding (NVENC, MAR-029) opt-in via GPU passthrough at
#     runtime (NVIDIA Container Toolkit). Documented in https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/docker.md.
#   • The runtime stage bundles dynamically linked ffmpeg/ffprobe built from
#     upstream source in the separate `mariner-ffmpeg` repo (published to
#     GHCR as a multi-arch manifest list) — Mariner shells out to them from
#     PATH (MAR-021/028/029/030). They are external binaries the image must
#     carry, never assumed on the host, and must match TARGETARCH.
#   • Slim Debian base, not distroless: keeps curl + ca-certificates
#     installable and the HEALTHCHECK simple. The ffmpeg binaries come from
#     the mariner-ffmpeg artifact image as two small COPY layers — Debian's
#     apt ffmpeg was ~430MB of codec libraries, a single layer that blows up
#     the image for no benefit. The artifact's shared-library deps (libass,
#     libaom, libvpl, Intel media driver, fonts) are installed below.
#   • Configuration is the standard MARINER_* env-var surface (env var →
#     file → default, MAR-002) — no Docker-specific config mechanism.

# The mariner-ffmpeg artifact image (built + published to GHCR by the
# separate mariner-ffmpeg repo). Declared at global scope so the pass-through
# stage below can use it in FROM — COPY --from cannot expand variables, so
# the artifact is pulled via a named stage instead. Override per build with
# `--build-arg MARINER_FFMPEG_IMAGE=...`.
ARG MARINER_FFMPEG_IMAGE=ghcr.io/mariner-hq/mariner-ffmpeg:9.0.1

# ── Stage 1: builder ──────────────────────────────────────────────────────────
# Debian trixie base so the produced binary's glibc matches the runtime
# stage. SQLite is statically linked (libsqlite3-sys bundled via sqlx), so
# no system C libraries are needed to build or run.
FROM rust:1-slim-trixie AS builder

WORKDIR /build

# Toolchain pin + manifests first so `cargo fetch` (the registry download —
# the bulk of build-time network I/O) is cached by Docker even when crate
# sources change. The registry cache mount persists downloaded crates across
# builds (BuildKit cache, exported via `type=gha` in the publish workflow),
# so a lockfile-unchanged rebuild skips the download entirely.
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
# ADR-003: sqlx macros compile against the checked-in offline metadata, and
# `.cargo/config.toml` sets SQLX_OFFLINE=true for every build. Both live at the
# workspace root, outside `COPY crates/`, and must be present before the
# release build (otherwise the macros try to reach a live DATABASE_URL).
COPY .cargo/config.toml .cargo/config.toml
COPY .sqlx ./.sqlx
COPY crates/types/Cargo.toml crates/types/Cargo.toml
COPY crates/naming/Cargo.toml crates/naming/Cargo.toml
COPY crates/providers/Cargo.toml crates/providers/Cargo.toml
COPY crates/media/Cargo.toml crates/media/Cargo.toml
COPY crates/subtitles/Cargo.toml crates/subtitles/Cargo.toml
COPY crates/markers/Cargo.toml crates/markers/Cargo.toml
COPY crates/db/Cargo.toml crates/db/Cargo.toml
COPY crates/core/Cargo.toml crates/core/Cargo.toml
COPY crates/api/Cargo.toml crates/api/Cargo.toml
COPY crates/mariner/Cargo.toml crates/mariner/Cargo.toml
COPY crates/mariner-bench/Cargo.toml crates/mariner-bench/Cargo.toml
COPY crates/mariner-chaos/Cargo.toml crates/mariner-chaos/Cargo.toml

# Dummy sources so `cargo fetch` can resolve the workspace (cargo requires
# at least one target per package); overwritten by the real COPY below.
# Library crates get a lib.rs, the two binary crates a main.rs. Keep this list
# in sync with `[workspace].members`; a missing member manifest makes
# `cargo fetch` fail before the real sources are copied.
RUN mkdir -p crates/types/src crates/naming/src crates/providers/src crates/media/src \
             crates/subtitles/src crates/markers/src crates/db/src crates/core/src crates/api/src \
             crates/mariner/src crates/mariner-bench/src crates/mariner-bench/benches \
             crates/mariner-chaos/src \
    && touch crates/types/src/lib.rs crates/naming/src/lib.rs \
             crates/providers/src/lib.rs crates/media/src/lib.rs \
             crates/subtitles/src/lib.rs crates/markers/src/lib.rs crates/db/src/lib.rs \
             crates/core/src/lib.rs crates/api/src/lib.rs \
             crates/mariner/src/main.rs crates/mariner-bench/src/main.rs \
             crates/mariner-bench/benches/filename_parse.rs \
             crates/mariner-chaos/src/lib.rs

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    cargo fetch --locked

# Full sources. `migrations/` is required: sqlx::migrate!() embeds the
# migration files into the binary at compile time (crates/db/src/db.rs).
# `themes/` is required: core's ThemeRegistry include_str!s the built-in
# appearance packages at compile time. The shared theme contract lives in `themes/` and is embedded by
# mariner-types too.
COPY crates/ ./crates/
COPY migrations/ ./migrations/
COPY themes/ ./themes/

# BuildKit may cache the `COPY crates/` layer and the /build/target cargo cache
# in a way that leaves a stale workspace-crate artifact (cargo's freshness
# check is mtime-based, and COPY does not always advance mtimes past the cached
# fingerprint — especially when the same builder also builds another checkout).
# Touch the copied sources so cargo re-hashes/recompiles the workspace crates;
# the dependency crates remain cached.
RUN find crates -type f -exec touch {} +

# --locked: Cargo.lock is committed — reproducible builds.
# --bin mariner: only the server binary, not the bench harness.
# The /build/target cache mount is the big one: cargo only recompiles the
# workspace crates on a source change — the ~200 dependency crates stay
# compiled across builds. Without it, every commit
# triggers a full cold rebuild (~7 min in the publish workflow). The binary
# is copied to a non-mounted path so COPY --from always sees it.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/build/target \
    cargo build --release --locked --bin mariner \
    && cp /build/target/release/mariner /build/mariner

# ── Stage 2: web builder (MAR-074) ────────────────────────────────────────────
# Node LTS builds the React SPA into static assets that the runtime stage
# copies into /app/web/dist — the mariner binary serves them at `/` with an
# index.html fallback. --frozen-lockfile mirrors cargo's --locked.
FROM node:26-trixie-slim AS web-builder

WORKDIR /build

COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
# pnpm global store cache mount: downloaded tarballs persist across builds,
# so a lockfile change doesn't re-download the whole dependency set.
# Node 26 no longer bundles Corepack (`corepack: not found`), so install the
# exact pnpm version from `packageManager` directly.
RUN --mount=type=cache,target=/root/.local/share/pnpm/store \
    npm install -g pnpm@11.7.0 && pnpm install --frozen-lockfile

COPY web/ ./
COPY themes/ /themes/
COPY CHANGELOG.md /CHANGELOG.md
RUN pnpm run build

# ── Stage 3: runtime dependencies ────────────────────────────────────────────
# The OS package layer is its own stage so CI can build and CVE-scan exactly
# this surface without compiling Rust or the web UI (`container-deps` in
# `ci.yml`). `runtime` below is the shipped image; the layers are identical.
FROM debian:trixie-slim AS runtime-deps

# ca-certificates — HTTPS to metadata providers (TMDb/TVDb/MusicBrainz/…).
# curl — HEALTHCHECK below + operator debugging.
# libva2/mesa-va-drivers + codec libs — the distro runtime deps of the
# (dynamically-linked) ffmpeg artifact: VAAPI stack, oneVPL (QSV) runtime,
# x264/x265/lame/opus/…, plus libass/libaom for subtitle burn-in and software
# AV1, and libzimg2 for HDR zscale tone mapping. fontconfig + DejaVu give libass a font to render.
# libzstd1, passwd — transitive base-image dependencies (via apt/curl and
# login.defs/shadow-utils). `apt-get install` does not upgrade an
# already-installed package just because the repo has a newer revision, so
# listing them explicitly is what picks up Debian security updates. When Trivy
# flags a fixed CVE in another base package, add that package here and rebuild
# — never allowlist a fixable CVE.
# The Intel VAAPI/QSV packages are amd64-only; gate them so an arm64 app image
# (V4L2-M2M targets) still builds.
ARG TARGETARCH
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        libva2 libva-drm2 mesa-va-drivers libdrm2 \
        libmp3lame0 libopus0 libvorbis0a libvorbisenc2 libx264-164 libx265-215 \
        libass9 libaom3 libzimg2 fontconfig fonts-dejavu-core \
        libzstd1 \
        passwd \
        libc6 libc-bin \
        libssl3t64 openssl openssl-provider-legacy \
    && if [ "$TARGETARCH" = "amd64" ]; then \
        apt-get install -y --no-install-recommends \
            libvpl2 intel-media-va-driver libmfx-gen1.2; \
    fi \
    && rm -rf /var/lib/apt/lists/*

# ── Stage 4: runtime ─────────────────────────────────────────────────────────
# The ffmpeg/ffprobe artifact — pulled via a pass-through stage (COPY --from
# cannot expand ARGs; FROM at global scope can). VAAPI uses Debian's matched
# libva + Mesa VA driver, installed directly here (same source as the
# artifact's builder), so ffmpeg finds them at the standard /usr/lib path.
FROM ${MARINER_FFMPEG_IMAGE} AS mariner-ffmpeg

FROM runtime-deps AS runtime

# The three COPY steps are separate layers on purpose: keeping every layer
# small was what let the old Gitea registry accept the push (its Cloudflare
# proxy rejected larger uploads with 413), and it keeps pull times short on
# GHCR. The artifact must exist before the first publish; run the
# mariner-ffmpeg repo's workflow once.
COPY --from=mariner-ffmpeg /usr/local/bin/ffmpeg /usr/local/bin/ffmpeg
COPY --from=mariner-ffmpeg /usr/local/bin/ffprobe /usr/local/bin/ffprobe
COPY --from=mariner-ffmpeg /usr/local/share/licenses/ffmpeg/COPYING.GPLv3 /usr/local/share/licenses/ffmpeg/COPYING.GPLv3

# Sanity-check the bundled binaries — fails the build early if the artifact
# image is ever wrong or a shared library is missing. First assert the ELF
# e_machine matches TARGETARCH (a single-arch ffmpeg artifact copied into the
# wrong runtime fails here clearly instead of qemu's loader error). Then
# `ffmpeg -version` loads every NEEDED library, so it catches an unstaged
# libass/libaom; the filter and encoder greps catch an accidentally-old
# artifact.
ARG TARGETARCH
RUN expected_elf="$(case "$TARGETARCH" in \
        amd64) printf '3e 00' ;; \
        arm64) printf 'b7 00' ;; \
        *) printf '' ;; \
    esac)" \
    && actual_elf="$(od -An -t x1 -j 18 -N 2 /usr/local/bin/ffmpeg | xargs)" \
    && if [ -n "$expected_elf" ] && [ "$actual_elf" != "$expected_elf" ]; then \
        echo "ffmpeg ELF machine ($actual_elf) does not match TARGETARCH=$TARGETARCH (expected $expected_elf)" >&2; \
        exit 1; \
    fi \
    && ffmpeg -version >/dev/null \
    && ffprobe -version >/dev/null \
    && ffmpeg -hide_banner -filters 2>/dev/null | grep -q ' subtitles ' \
    && ffmpeg -hide_banner -encoders 2>/dev/null | grep -q ' libaom-av1 '

# Data root. The config defaults already point every writable path here:
#   ./data/mariner.db   → SQLite database (MAR-003)
#   ./data/subtitles    → subtitle cache  (MAR-030)
#   ./data/hls          → HLS segment cache (MAR-031)
# so a single /app/data volume mount covers all three. See https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/docker.md
# §Volume conventions.
WORKDIR /app

COPY --from=builder /build/mariner /usr/local/bin/mariner
# Built SPA (MAR-074): served at `/`; relative to /app so web/dist resolves.
COPY --from=web-builder /build/dist /app/web/dist

# Non-root runtime user (uid 1000). /app is writable so the relative ./data
# defaults work out of the box; bind-mounted data dirs must be writable by
# this uid (https://github.com/mariner-hq/mariner-docs/blob/main/docs/guide/docker.md §Volume conventions). Home/XDG cache point at a
# writable dir so Mesa's radeonsi shader cache and friends don't try to create
# /home/mariner (which doesn't exist / isn't writable) and spam "Permission
# denied" shutdowns.
RUN useradd --uid 1000 --no-create-home mariner \
    && mkdir -p /app/data /tmp/mariner-cache \
    && chown -R mariner:mariner /app /tmp/mariner-cache

ENV HOME=/tmp/mariner-cache
ENV XDG_CACHE_HOME=/tmp/mariner-cache/.cache

USER mariner

EXPOSE 7797

# The server drains the job queue on SIGTERM; make sure Docker sends it to the
# process directly (PID 1) and does not rely on the default SIGTERM-to-shell.
STOPSIGNAL SIGTERM

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:7797/api/v1/health/ready

# `docker run mariner [config-path]` — an optional mariner.toml path can be
# appended (Config::load's explicit-path branch, MAR-002). Without it, the
# image resolves defaults + MARINER_* env vars.
ENTRYPOINT ["mariner"]
