# syntax=docker/dockerfile:1
#
# Mariner — multi-stage Docker image (MAR-039).
#
# Design decisions (see .agents/tasks.md MAR-039):
#   • One image, no variant matrix — software transcoding always available,
#     hardware transcoding (NVENC, MAR-029) opt-in via GPU passthrough at
#     runtime (NVIDIA Container Toolkit). Documented in docs/deployment.md.
#   • The runtime stage bundles ffmpeg/ffprobe — Mariner shells out to them
#     from PATH (MAR-021/028/029/030). They are external binaries the image
#     must carry, never assumed on the host.
#   • Slim Debian base, not distroless: distroless images have no package
#     manager to install ffmpeg, and hand-copying ffmpeg's dynamic-library
#     closure into distroless is more fragile than a slim base. ffmpeg
#     dominates the image size either way (docs/deployment.md §Image size).
#   • Configuration is the standard MARINER_* env-var surface (env var →
#     file → default, MAR-002) — no Docker-specific config mechanism.
#
# ── Stage 1: builder ──────────────────────────────────────────────────────────
# Debian bookworm base so the produced binary's glibc matches the runtime
# stage. SQLite is statically linked (libsqlite3-sys bundled via sqlx), so
# no system C libraries are needed to build or run.
FROM rust:1-slim-bookworm AS builder

WORKDIR /build

# Toolchain pin + manifests first so `cargo fetch` (the registry download —
# the bulk of build-time network I/O) is cached by Docker even when crate
# sources change.
COPY rust-toolchain.toml Cargo.toml Cargo.lock ./
COPY crates/core/Cargo.toml crates/core/Cargo.toml
COPY crates/api/Cargo.toml crates/api/Cargo.toml
COPY crates/mariner/Cargo.toml crates/mariner/Cargo.toml
COPY crates/mariner-bench/Cargo.toml crates/mariner-bench/Cargo.toml

# Dummy sources so `cargo fetch` can resolve the workspace (cargo requires
# at least one target per package); overwritten by the real COPY below.
RUN mkdir -p crates/core/src crates/api/src crates/mariner/src crates/mariner-bench/src \
    && touch crates/core/src/lib.rs crates/api/src/lib.rs \
           crates/mariner/src/main.rs crates/mariner-bench/src/main.rs

RUN cargo fetch --locked

# Full sources. `migrations/` is required: sqlx::migrate!() embeds the
# migration files into the binary at compile time (crates/mariner/src/db.rs).
COPY crates/ ./crates/
COPY migrations/ ./migrations/

# --locked: Cargo.lock is committed — reproducible builds.
# --bin mariner: only the server binary, not the bench harness.
RUN cargo build --release --locked --bin mariner

# ── Stage 2: web builder (MAR-074) ────────────────────────────────────────────
# Node LTS builds the React SPA into static assets that the runtime stage
# copies into /app/web/dist — the mariner binary serves them at `/` with an
# index.html fallback. --frozen-lockfile mirrors cargo's --locked.
FROM node:22-bookworm-slim AS web-builder

WORKDIR /build

COPY web/package.json web/pnpm-lock.yaml web/pnpm-workspace.yaml ./
RUN corepack enable && pnpm install --frozen-lockfile

COPY web/ ./
RUN pnpm run build

# ── Stage 3: runtime ─────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

# ffmpeg (which also provides ffprobe) — the required host dependency.
# ca-certificates — HTTPS to metadata providers (TMDb/TVDb/MusicBrainz/…).
# curl — HEALTHCHECK below + operator debugging.
# The `ffmpeg -version` sanity check fails the build early if apt ever ships
# a broken package set.
RUN apt-get update \
    && apt-get install -y --no-install-recommends \
        ffmpeg \
        ca-certificates \
        curl \
    && rm -rf /var/lib/apt/lists/* \
    && ffmpeg -version >/dev/null \
    && ffprobe -version >/dev/null

# Data root. The config defaults already point every writable path here:
#   ./data/mariner.db   → SQLite database (MAR-003)
#   ./data/subtitles    → subtitle cache  (MAR-030)
#   ./data/hls          → HLS segment cache (MAR-031)
# so a single /app/data volume mount covers all three. See docs/deployment.md
# §Volume conventions.
WORKDIR /app

COPY --from=builder /build/target/release/mariner /usr/local/bin/mariner
# Built SPA (MAR-074): served at `/`; relative to /app so web/dist resolves.
COPY --from=web-builder /build/dist /app/web/dist

# Non-root runtime user (uid 1000). /app is writable so the relative ./data
# defaults work out of the box; bind-mounted data dirs must be writable by
# this uid (docs/deployment.md §Volume conventions).
RUN useradd --uid 1000 --no-create-home mariner \
    && mkdir -p /app/data \
    && chown -R mariner:mariner /app

USER mariner

EXPOSE 7797

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:7797/api/v1/health

# `docker run mariner [config-path]` — an optional mariner.toml path can be
# appended (Config::load's explicit-path branch, MAR-002). Without it, the
# image resolves defaults + MARINER_* env vars.
ENTRYPOINT ["mariner"]
