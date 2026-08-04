# Mariner in Docker

Mariner ships as a single Docker image (MAR-039). One image covers both
software and hardware transcoding -- there is no `-cpu` / `-nvenc` tag
matrix to maintain.

| What | Where |
|---|---|
| `Dockerfile` | repo root -- multi-stage: Rust build stage → slim Debian runtime |
| Compose example | `docker-compose.yml` (repo root) |
| Reverse proxies | `docs/remote-access.md` + `docs/remote-access/` |
| Config reference | `crates/core/src/config.rs` (env-var mapping table) |

---

## What the image contains

- **The `mariner` server binary** -- statically links SQLite; the only
  runtime dependencies are the external binaries Mariner shells out to.
- **ffmpeg + ffprobe** (Debian bookworm's `ffmpeg` package -- 5.1.x at
  build time). Mariner resolves both from `PATH` at runtime -- probing
  (MAR-021), software transcoding (MAR-028), subtitle
  extraction/conversion (MAR-030), and HLS segmentation (MAR-031) all
  depend on them. The image carries them so nothing is assumed on the
  host. Debian's build includes the `h264_nvenc`/`hevc_nvenc` encoders
  (verified in the shipped image), so GPU passthrough works when the
  host provides it.
- **ca-certificates** -- HTTPS to metadata providers (TMDb, TVDb,
  MusicBrainz, iTunes, Wikipedia).
- **A non-root user** (`mariner`, uid 1000) -- the server never runs as
  root.
- **A `HEALTHCHECK`** -- `curl -fsS http://127.0.0.1:7797/api/v1/health`.

---

## Quick start

```bash
# Build the image (release build -- give it a few minutes the first time)
docker build -t mariner .

# Run it -- config comes from MARINER_* env vars (see §Configuration)
docker run -d \
  --name mariner \
  -p 7797:7797 \
  -e MARINER_SERVER__BIND_ADDRESS=0.0.0.0 \
  -e "MARINER_LIBRARIES=/media/movies;/media/tv" \
  -v /path/to/your/media:/media:ro \
  -v mariner-data:/app/data \
  mariner

# Smoke test
curl http://127.0.0.1:7797/api/v1/health
# → {"status":"ok"}
```

First start runs the SQLite migrations (embedded in the binary) and
creates the admin account via `POST /api/v1/auth/register` -- the same
first-run flow as a host install (see README "First-run setup").

## docker-compose

The repo's `docker-compose.yml` is a working example:

```bash
docker compose up -d
```

It wires the essentials (port, read-only media mount, persistent data
mount, JSON logs, `trusted_proxies` for the Docker bridge gateway) and
has a commented-out GPU block for hardware transcoding (§Hardware
transcoding).

---

## Configuration

**No Docker-specific config mechanism.** The image reads the exact same
three-layer config system as a host install (MAR-002):

```
defaults → mariner.toml (optional) → MARINER_* env vars
```

- **Env vars win** -- set them in the container (compose `environment:`
  or `docker run -e`). Every variable is documented in
  `crates/core/src/config.rs`. The ones a Docker user typically touches:

  | Env var | Default | Purpose |
  |---|---|---|
  | `MARINER_SERVER__BIND_ADDRESS` | `127.0.0.1` | **must be `0.0.0.0` in a container** or the port mapping won't be reachable |
  | `MARINER_SERVER__PORT` | `7797` | HTTP port |
  | `MARINER_SERVER__TRUSTED_PROXIES` | *(empty)* | comma-separated proxy IPs whose `X-Forwarded-*` are trusted -- **Docker bridge gateway `172.17.0.1`** (see remote-access doc) |
  | `MARINER_SERVER__PUBLIC_URL` | *(none)* | externally-visible base URL for absolute URLs |
  | `MARINER_LIBRARIES` | *(empty)* | **semicolon-separated** library roots |
  | `MARINER_DATABASE__PATH` | `./data/mariner.db` | SQLite file |
  | `MARINER_SUBTITLES__CACHE_DIR` | `./data/subtitles` | subtitle cache (MAR-030) |
  | `MARINER_HLS__CACHE_DIR` | `./data/hls` | HLS segment cache (MAR-031) |
  | `MARINER_LOGGING__FORMAT` | `text` | `json` recommended for `docker logs` |
  | `MARINER_PROVIDERS__TMDB__KEY` / `__TVDB__KEY` | *(none)* | metadata provider keys (MAR-037) |

- **A config file also works** -- mount one at `/app/mariner.toml` (the
  working directory) or pass an explicit path:

  ```bash
  docker run -d \
    -v /path/to/mariner.toml:/app/mariner.toml:ro \
    -v /path/to/your/media:/media:ro \
    -v mariner-data:/app/data \
    mariner
  # or, with the file elsewhere:   docker run mariner /config/mariner.toml
  ```

  An explicit path must exist (error at startup); the default
  `/app/mariner.toml` is silently skipped when absent. Either way, env
  vars still override the file.

---

## Volume conventions

| Mount | Container path | Purpose |
|---|---|---|
| Media library | `/media` (or any path you set in `MARINER_LIBRARIES`) | Scanned read-only -- `:ro`. Mariner never writes into libraries |
| Data | `/app/data` | **All three writable defaults under one mount**: SQLite DB (`mariner.db`), subtitle cache (`subtitles/`), HLS cache (`hls/`) |

The config defaults already point every writable path under `/app/data`,
so one mount is enough. If you relocate any of them via env vars, mount
those paths too.

**Permissions:** the server runs as uid 1000. A **named volume**
(`mariner-data:/app/data`) needs nothing -- Docker seeds ownership from
the image. A **bind mount** needs the host directory writable by uid
1000:

```bash
sudo chown -R 1000:1000 ./data
```

Media mounts are read-only, so their ownership is irrelevant.

---

## Hardware transcoding (NVENC)

Software transcoding works out of the box in every container. Hardware
transcoding (MAR-029) requires three things on the **host**, none of
which the image can or should check at build time:

1. An NVIDIA GPU + driver with NVENC support.
2. The **NVIDIA Container Toolkit** installed and configured as the
   default runtime -- [install guide](https://docs.nvidia.com/datacenter/cloud-native/container-toolkit/latest/install-guide.html).
3. The GPU passed into the container with the `video` capability (this
   is what exposes NVENC/NVDEC to ffmpeg).

In compose, uncomment the `deploy:` block in the repo's
`docker-compose.yml`:

```yaml
deploy:
  resources:
    reservations:
      devices:
        - driver: nvidia
          count: all
          capabilities: [gpu, video]
```

With `docker run` instead:

```bash
docker run -d --gpus all --env NVIDIA_DRIVER_CAPABILITIES=video ...
```

Then verify the GPU path works from inside the container before blaming
Mariner:

```bash
docker exec mariner ffmpeg -hide_banner -encoders | grep -i nvenc
# → h264_nvenc, hevc_nvenc … (present in the shipped image)
```

The encoders are compiled into the image's ffmpeg; **if they don't
appear at runtime, the GPU is not being passed through** -- fix the
container runtime, not Mariner. Mariner's NVENC startup detection
(MAR-029) decides per transcode whether a GPU is available; without one
it falls back to software.

> **Important:** an NVIDIA Container Toolkit missing from the host does
> **not** break the image -- `--gpus`/`deploy` simply fail, and Mariner
> keeps transcoding in software. The failure is loud (container start
> error), not a silent runtime mystery.

---

## Image size

Measured on this build (bookworm-slim runtime, amd64, ffmpeg 5.1.9):

| Component | Size |
|---|---|
| **`mariner:latest` total** | **797 MB** |
| Debian bookworm-slim base | ~85 MB |
| ffmpeg + codec dependencies (the apt layer) | ~477 MB |
| `mariner` binary | 22 MB |
| everything else (non-root user, curl, ca-certificates) | a few MB |

The Rust binary is the small part (22 MB). ffmpeg and its codec library
set (libx264/x265, vpx, aom, dav1d, ass, …) are what make the image look
"big" -- that is the price of bundling a real transcode engine, and it is
exactly what the runtime needs. Compared to other self-hosted media
servers that ship their own ffmpeg builds, this is the same ballpark;
you cannot get much smaller while keeping software transcoding,
subtitle conversion, and HLS segmentation in the image.

`docker history` shows the same breakdown in layer form:

```
477 MB  RUN apt-get install ... ffmpeg ca-certificates curl ...
 22 MB  COPY target/release/mariner
 85 MB  debian:bookworm-slim base
```

---

## Reverse proxy / remote access

The image has no proxy of its own. Put Traefik, Caddy, nginx, or
cloudflared in front of it exactly as documented in
[`docs/remote-access.md`](remote-access.md) -- the compose example in the
Traefik doc (`docs/remote-access/traefik.example`) already uses this
image. Remember to set `MARINER_SERVER__TRUSTED_PROXIES` to the Docker
bridge gateway (`172.17.0.1`) when proxying from another container, and
`MARINER_SERVER__PUBLIC_URL` when the proxy terminates TLS.

---

## Notes and current limits

- **No scan trigger in v1.** The server does not scan on startup and has
  no scan endpoint yet (deferred -- see `.agents/tasks.md`), so a fresh
  container has an empty library until populated. The scan → enrich →
  stream flow is exercised by the test suite and the `mariner-bench`
  harness on the host. This is a server gap, not a Docker one -- nothing
  in the image changes it.
- **No ARM builds in v1** (out of scope for MAR-039).
- **No Kubernetes manifests / Helm charts in v1** -- the image is plain
  Docker; compose/stack users can wrap it themselves.
