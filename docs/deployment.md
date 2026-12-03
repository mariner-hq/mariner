# Deployment

Mariner ships as **one server, two distribution models** (MAR-039 / MAR-040):

| Path | ffmpeg/ffprobe | Best for |
|---|---|---|
| **Docker image** | **Bundled** in the image | "Batteries included" -- one command, everything works |
| **Single binary** | **Required separate install** | Minimal-footprint installs; users who manage their own system packages |

This is a deliberate split, not an oversight. See
[The ffmpeg decision](#the-ffmpeg-decision-why-it-is-not-bundled).

Both paths share the same first-run flow: migrations run automatically on
start, then `POST /api/v1/auth/register` creates the admin account.

---

## Path 1: Docker (MAR-039)

One image covers both software and hardware transcoding -- there is no
`-cpu` / `-nvenc` tag matrix to maintain.

### What the image contains

- **The `mariner` server binary** -- statically links SQLite.
- **The built web UI** (MAR-074 / ADR-031) -- the React SPA at `/app/web/dist`,
  served by the binary at `/` (login, home shell; feature pages pending
  design). Built by a `node:22-trixie-slim` stage in the Dockerfile.
- **ffmpeg + ffprobe** -- dynamically linked binaries built from upstream
  source in the separate
  [`mariner-ffmpeg`](https://github.com/mariner-hq/mariner-ffmpeg) repo
  (published to GHCR as `mariner-ffmpeg:<version>`). Mariner resolves both
  from `PATH` at runtime -- probing, software transcoding, subtitle
  extraction/conversion, and HLS segmentation all depend on them. The build
  includes `libx264`, `libx265`, `libaom-av1`, the NVENC encoders
  (`h264_nvenc`/`hevc_nvenc`/`av1_nvenc`), QSV (`h264_qsv`/`hevc_qsv`),
  VAAPI (`h264_vaapi`/`hevc_vaapi`/`av1_vaapi`), V4L2-M2M, and the
  `ass`/`subtitles` filters (libass + fonts). VAAPI/QSV work through the
  distro runtime libraries installed in the image (`libva`,
  `mesa-va-drivers`, `libvpl2`, Intel's iHD/oneVPL runtime), so GPU
  passthrough works when the host provides it. NVENC requires host driver
  **≥ 530.41.03** (NVENC API 12.1) — see the NVENC section.
- **ca-certificates** -- HTTPS to metadata providers.
- **A non-root user** (`mariner`, uid 1000).
- **A `HEALTHCHECK`** -- `curl -fsS http://127.0.0.1:7797/api/v1/health`.

### Distribution (producer / consumer split)

This repo is a **pure artifact producer** — its CI only builds and publishes
images. Deployment is a **separate consumer repo's** job, mirroring how
upstream tools (Jellyfin, Navidrome, Immich) are handled:

| Who | What | Where |
|---|---|---|
| Producer (this repo) | `.github/workflows/publish.yml` — builds `mariner-app`, pushes `:<sha>` + `:latest` on `main`, `:X.Y.Z` + `:vX.Y.Z` on semver tags; scans the digest, signs it, and publishes SBOMs (see Release integrity) | `ghcr.io/mariner-hq/mariner-app` |
| Producer (separate repo) | [`mariner-ffmpeg`](https://github.com/mariner-hq/mariner-ffmpeg) — builds the ffmpeg artifact image (manual, per ffmpeg version) | `ghcr.io/mariner-hq/mariner-ffmpeg` |
| Consumer (separate repo) | a `docker-compose.yml` pinning an image tag (e.g. `mariner-app:0.4.0`), plus the `MARINER_*` env block and the deploy webhook | your own repo |

Upgrading Mariner = bumping the pinned tag in the consumer repo, exactly
like upgrading Jellyfin — deployments stay deliberate, and no deploy
secrets live in the source repo. The `dokploy.env.example` at the repo root
documents the full `MARINER_*` env surface to paste into Dokploy.

When the ffmpeg artifact is republished, rebuild the app with **`--pull`**
(or `pull: true` in the publish workflow): `:9.0.1` is a mutable tag, and a
cached manifest otherwise shadows the new digest. For reproducible deploys
pin the app image **by digest**, not just the version tag.

### Release integrity (SBOM, CVE scan, signatures)

Every publish (ADR-104) produces the metadata a deployment owner needs to
verify what they run. Nothing here changes how a deployment behaves.

**SBOM.** `scripts/sbom.sh` generates CycloneDX (JSON, spec 1.5) SBOMs with
`cargo-cyclonedx` pinned to 0.5.10:

| File (`dist/sbom/`) | Contents |
|---|---|
| `mariner-<ver>.cdx.json` | the shipped `mariner` binary's full dependency closure — every workspace crate plus its third-party crates |
| `mariner-<ver>-workspace.tar.gz` | one SBOM per workspace member, for per-crate audits |
| `SHA256SUMS.txt` | checksums of both files above |
| `version.txt` | the version they were generated for |

`SOURCE_DATE_EPOCH` defaults to the HEAD commit time, so the primary
`mariner-<ver>.cdx.json` is byte-identical when regenerated from the same
commit (the workspace tarball records file mtimes, so only its *contents* are
stable). Locally:

```bash
cargo install cargo-cyclonedx --version 0.5.10 --locked
bash scripts/sbom.sh                     # → dist/sbom/
```

On `vX.Y.Z` tags the files (plus `.bundle` signatures) are attached to the
GitHub release; `main` builds keep them as workflow artifacts (90 days).

**Container scan.** After the push, trivy scans the **pushed digest** and
fails the publish on **CRITICAL/HIGH findings that have an upstream fix**
(`--ignore-unfixed` — an advisory the base image cannot patch yet is not
something a Mariner commit can fix, so it is reported, not gated). Accepted
findings go in `.trivyignore.yaml`, one vulnerability id at a time, with a
reason and an expiry date: the entry stops applying on that date and the
finding gates again. Never widen the severity filter or drop
`ignore-unfixed` to go green. The gate prints trivy's table into the run log;
the machine-readable record (packages + vulnerabilities) is kept as the
`container-scan` artifact.

**Signatures (cosign keyless).** No long-lived signing key exists: cosign
mints a short-lived Fulcio certificate from the workflow's GitHub OIDC token
(`id-token: write`) and records the signature in Rekor. The image digest is
signed, the workspace SBOM is attested to that digest, and each release file
gets a keyless blob signature. Verify with the workflow as the expected
identity:

```bash
DIGEST=sha256:<digest shown in the publish run>

cosign verify "ghcr.io/mariner-hq/mariner-app@${DIGEST}" \
  --certificate-identity-regexp '^https://github\.com/mariner-hq/mariner/\.github/workflows/publish\.yml@refs/(heads/main|tags/v.*)$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com

cosign verify-attestation --type cyclonedx "ghcr.io/mariner-hq/mariner-app@${DIGEST}" \
  --certificate-identity-regexp '^https://github\.com/mariner-hq/mariner/\.github/workflows/publish\.yml@refs/(heads/main|tags/v.*)$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com

cosign verify-blob --bundle "mariner-<ver>.cdx.json.bundle" \
  --certificate-identity-regexp '^https://github\.com/mariner-hq/mariner/\.github/workflows/publish\.yml@refs/tags/v.*$' \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com \
  "mariner-<ver>.cdx.json"
```

If keyless signing cannot run, it must be a loud failure, never a silent
skip: the `sign-image` job depends on the build and the CVE gate, so a green
publish always implies a signed digest, and the `release` job fails if the
signature bundles cannot be produced. The known blockers to check before a
release are: Actions OIDC disabled on the repository (a GitHub Enterprise
Server without OIDC is the unsupported case) and an org policy that strips
`id-token: write`. Registry mirrors that cannot accept cosign's OCI
signature tag break `sign-image` the same way.

**Not covered yet.** The single-binary tarballs are checksummed by
`scripts/release.sh` but are not signed by CI (ADR-029 keeps release
assembly in the script); a future release workflow can reuse these exact
cosign steps.

### Supply-chain gates (CI)

`ci.yml` runs two scanners next to the build gates:

| Job | Tool (pinned) | Scope | Baseline on 2026-11-29 |
|---|---|---|---|
| `secret-scan` | gitleaks 8.30.1, checksum-verified download | full git history, not just the diff | clean after two documented allowlists (613 commits) |
| `sast` | semgrep 1.187.0, `p/typescript`, ERROR severity | TS/JS under `web/src/` | 0 findings / 645 files |

Both jobs start **observe-only** (`continue-on-error: true`): a finding is
reported in the run and its SARIF artifact but does not fail the merge.
Neither scanner has run on a hosted runner yet; a scanner that turns every
PR red on a pipeline bug is a scanner someone switches off.

**Flip to blocking** (delete `continue-on-error` from the job) once one
green cycle on `main` is recorded — one job per PR, so a regression is
attributable. The measured baselines above are clean, so the flip should be
a no-op on current code.

**Allowlists — the only sanctioned way to accept a finding:**

- `.gitleaks.toml` extends the default rule set. Every entry is path-scoped
  (never a broad regex), carries a reason, and is reviewed like code. The
  two entries that exist cover a synthetic provider key in a unit-test
  fixture and a gitignored agent scratch file that was committed by mistake
  once — neither is a live credential.
  **A real credential is rotated (see `SECURITY.md`), never allowlisted.**
- `.trivyignore.yaml` for container findings: per vulnerability id, with a
  `statement` and an `expired_at` date that re-arms the gate.
- semgrep has no allowlist yet; suppress a false positive inline with
  `# nosemgrep: <rule-id>` plus a one-line reason, which keeps it visible in
  review instead of hiding in a config file.

**What each scanner does not cover.** semgrep's rule packs have no Rust
coverage today (the `p/rust` pack yields no rules), so the Rust server is not
SAST-scanned — those crates are covered by `clippy` (workspace,
`-D warnings`), `cargo-deny` (advisories, bans, licenses, sources) and
`cargo-audit` (RustSec). gitleaks sees committed history only: an env var and
a runtime secret are out of scope, which is why `MARINER_*` keys are never
baked into the image.

**Requirements and local runs.** The semgrep job fetches rule packs from
semgrep.dev (network, no account token, metrics off); a network-isolated
runner needs the packs vendored first. Same scan locally:

```bash
pip install "semgrep==1.187.0"
semgrep scan --config p/typescript --severity ERROR --exclude target web

gitleaks git --config .gitleaks.toml --redact .   # needs gitleaks 8.30.1
```

**Pinning.** The actions these gates add are pinned to full commit SHAs with
the release tag in a trailing comment (see `publish.yml`); CLI tools are
pinned by version (cargo-cyclonedx 0.5.10, trivy v0.70.0, gitleaks 8.30.1,
semgrep 1.187.0), and the gitleaks tarball is checksum-verified. The
pre-existing Docker/GitHub `@vN` pins are untouched; converting the older
steps to SHAs plus automated bumping is follow-up work.

### Multi-arch — gated on the ffmpeg artifact

The published image is **linux/amd64 only**. `platforms:
linux/amd64,linux/arm64` is deliberately absent from `publish.yml`:
the runtime stage `COPY --from`'s a single-arch `mariner-ffmpeg` image, so an
arm64 build would silently ship amd64 ffmpeg binaries. Enabling arm64 means,
in order:

1. publish `mariner-ffmpeg` for arm64 (per-arch tags or one manifest list),
2. make the Dockerfile's ffmpeg pass-through stage arch-aware (the runtime
   dependency install already gates the Intel-only packages by `TARGETARCH`),
3. then add `platforms:` to `publish.yml` — `scripts/adr/guards/adr-104.sh`
   fails the build if `platforms:` appears before that.

### Quick start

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

The repo's `docker-compose.yml` is a working example -- it wires ports,
media + data volumes, JSON logs, and the Docker bridge gateway
`trusted_proxies` value, with a commented GPU block:

```bash
docker compose up -d
```

### Configuration

**No Docker-specific config mechanism.** The image reads the exact same
three-layer config system as a host install (defaults → `mariner.toml` →
`MARINER_*` env vars). Env vars win -- set them in the container. The ones
a Docker user typically touches:

| Env var | Default | Purpose |
|---|---|---|
| `MARINER_SERVER__BIND_ADDRESS` | `127.0.0.1` | **must be `0.0.0.0` in a container** or the port mapping won't be reachable |
| `MARINER_SERVER__PORT` | `7797` | HTTP port |
| `MARINER_SERVER__TRUSTED_PROXIES` | *(empty)* | comma-separated proxy IPs whose `X-Forwarded-*` are trusted -- **Docker bridge gateway `172.17.0.1`** |
| `MARINER_SERVER__PUBLIC_URL` | *(none)* | externally-visible base URL for absolute URLs |
| `MARINER_LIBRARIES` | *(empty)* | **semicolon-separated** library roots |
| `MARINER_DATABASE__PATH` | `./data/mariner.db` | SQLite file |
| `MARINER_DATABASE__MAX_CONNECTIONS` | `4` | read-pool size (writes use a separate single-writer connection) |
| `MARINER_DATABASE__EVENTS_MAX_CONNECTIONS` | `2` | activity-feed pool size |
| `MARINER_DATABASE__IDLE_TIMEOUT_SECONDS` | `90` | close idle read connections |
| `MARINER_DATABASE__ACQUIRE_TIMEOUT_SECONDS` | `5` | fail fast instead of queuing indefinitely |
| `MALLOC_ARENA_MAX` | `2` | glibc arena cap; the binary reads it and clamps to **2–8** (unset/invalid → 2). Raise toward 8 if scan-heavy hosts show allocator contention. |
| `MARINER_SUBTITLES__CACHE_DIR` | `./data/subtitles` | subtitle cache |
| `MARINER_HLS__CACHE_DIR` | `./data/hls` | HLS segment cache |
| `MARINER_TRICKPLAY__CACHE_DIR` | `./data/trickplay` | trickplay sprite cache |
| `MARINER_DOWNLOADS__CACHE_DIR` | `./data/downloads` | download cache |
| `MARINER_LOGGING__FORMAT` | `text` | `json` recommended for `docker logs` |
| `MARINER_PROVIDERS__TMDB__KEY` / `__TVDB__KEY` | *(none)* | metadata provider keys |

A config file also works -- mount one at `/app/mariner.toml` (the working
directory) or pass an explicit path:

```bash
docker run -d \
  -v /path/to/mariner.toml:/app/mariner.toml:ro \
  -v /path/to/your/media:/media:ro \
  -v mariner-data:/app/data \
  mariner
# or, with the file elsewhere:   docker run mariner /config/mariner.toml
```

An explicit path must exist (error at startup); the default
`/app/mariner.toml` is silently skipped when absent. Either way, env vars
still override the file.

### Volume conventions

| Mount | Container path | Purpose |
|---|---|---|
| Media library | `/media` (or any path you set in `MARINER_LIBRARIES`) | Scanned read-only -- `:ro`. Mariner never writes into libraries |
| Data | `/app/data` | **All writable defaults under one mount**: SQLite DB, subtitle cache, HLS cache, trickplay, downloads |

The config defaults already point every writable path under `/app/data`,
so one mount is enough. If you relocate any of them via env vars, mount
those paths too.

**Permissions:** the server runs as uid 1000. A **named volume**
(`mariner-data:/app/data`) needs nothing. A **bind mount** needs the host
directory writable by uid 1000:

```bash
sudo chown -R 1000:1000 ./data
```

### Hardware transcoding (NVENC)

Software transcoding works out of the box in every container. Hardware
transcoding requires three things on the **host**, none of which the image
can or should check at build time:

1. An NVIDIA GPU + driver with NVENC support.
2. The **NVIDIA Container Toolkit** installed and configured as the
   default runtime.
3. The GPU passed into the container with the `video,compute` capabilities
   (`video` carries the encode/decode libraries, `compute` carries CUDA).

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
docker run -d --gpus all --env NVIDIA_DRIVER_CAPABILITIES=video,compute ...
```

Then verify the GPU path actually works from inside the container before
blaming Mariner. The right health check is a real encode — a compile-in
`-encoders` grep passes even when the GPU/driver mismatch makes every
encode fail:

```bash
# Listing the encoder proves it's *compiled in*, not that it works:
docker exec mariner ffmpeg -hide_banner -encoders | grep -i nvenc

# A real init probe — this is the check that matters on a Blackwell GPU
# with an older ffmpeg build. Use 320×180 + `-pix_fmt yuv420p`: smaller
# frames (below NVENC's ~145×45 minimum) and 10-bit inputs fail a *healthy*
# GPU, exactly the false negative Mariner's own probe avoids:
docker exec mariner ffmpeg -f lavfi -i testsrc=duration=0.2:size=320x180:rate=30 \
  -pix_fmt yuv420p -c:v h264_nvenc -frames:v 1 -f null -
```

If the encoders don't appear at runtime, the GPU is not being passed
through -- fix the container runtime, not Mariner. A missing Container
Toolkit does **not** break the image: `--gpus`/`deploy` fail loudly at
container start, and Mariner keeps transcoding in software.

**NVENC driver floor.** The current artifact is built against NVENC API
**12.1**, so the host Linux driver must be **≥ 530.41.03**. The check runs
when an encoder session opens, so a driver below the floor disables **every**
NVENC codec (H.264/HEVC included), not just AV1. Mariner logs
`Driver does not support the required nvenc API version`, fails the boot
probe, and falls back to software. Cards supported by the 530+ driver branch
(Maxwell 2 and newer) are fine; Kepler-era cards (last supported by 470)
need a legacy artifact. Debian 12's stock 525 driver is below the floor —
install NVIDIA's driver repository (or use a legacy artifact). The previous
artifact required driver 610 (NVENC API 13.1), which excluded most hosts.

Two failure signatures:

- `Driver does not support the required nvenc API version` — host driver
  below the artifact's API floor: upgrade the driver, or use an artifact
  built against an older NVENC API.
- `CreateInputBuffer failed: invalid param` — the artifact was built against
  older NVENC headers than the GPU/driver expects: upgrade the artifact
  (and the driver).

Mariner resolves hardware acceleration from the unified `[hardware]` config
section at startup and runs an **init probe** on each selected mechanism (one
real `testsrc → null` encode for encoding, a real hwaccel decode for
trickplay — not just an `-encoders` grep) before trusting it. When the probe
passes, `[hardware.encoding]` selects the encoder for HLS sessions and
transcodes; when it fails, Mariner logs a
clear warning (`hardware encoding unavailable: <reason>`) and fails
**closed** to software — a broken encoder shows up at boot instead of a
silent per-session CPU fallback. Each HLS session additionally keeps its
grace-period fallback, so a hardware encoder that dies *at session start*
retries once with software and keeps playing.

> **Black video with sound on a transcoded file?** The root cause is a
> **pixel-format mismatch**. Mariner now forces 8-bit 4:2:0 two ways: `format=yuv420p`
> at the end of each HLS tier's filter chain (the strong guarantee — a 10-bit
> source can't reach the encoder as `p010le`, which is what makes ffmpeg's
> NVENC fail `CreateInputBuffer failed: invalid param (8)`, per WebmGenerator#121 /
> gyroflow#1029) plus `-pix_fmt yuv420p` on the encoder. That fixes both the
> black-video-with-sound fallback and the NVENC format rejection.
> **GPU fans still idle?** First: that is **normal** for NVENC — it is a
> dedicated encoder block that runs well below the GPU's fan curve, so a single
> HLS encode leaves the fans off even while it works. Do **not** use the fans as
> the "is it working" signal. Mariner no longer passes x264-only options
> (`-keyint_min`, `-flags +cgop`) to `h264_nvenc`; NVENC keeps `-g 48` and
> nothing it rejects. Confirm NVENC is *actually* encoding with
> `docker exec mariner nvidia-smi dmon -s u -d 2` while playing — the `enc`
> column going above 0% during playback is proof NVENC is doing the encode
> (a healthy 1080p session shows ~15&#8211;30% `enc` with low `gpu`/`sm`). A single
> idle-but-successful health check looks like:
> `docker exec mariner ffmpeg -f lavfi -i testsrc=duration=0.2:size=320x180:rate=30
> -pix_fmt yuv420p -c:v h264_nvenc -frames:v 1 -f null -` (exit 0 = healthy).
> If the `enc` column stays 0% even during playback, that's when to suspect a
> real failure — check the container's ffmpeg was built against nv-codec-headers
> current enough for the host driver (Blackwell).
> **Optimal NVENC quality/speed params (community-verified):** prefer NVENC's
> own vocabulary over x264's: `-preset p1…p7` (p7 = best), `-rc:v vbr`, `-cq:v 23`
> (or `-rc constqp -qp` on old SDKs), `-tune hq`, `-spatial_aq 1 -aq-strength 8`.
> A `-b:v`-only control with x264-style GOP flags is NVENC's least-compatible
> path — the main reason to keep the init probe simple and build quality via
> `-preset`/`-rc` when tuning.

One block makes this `[hardware]`-only for most users:

```toml
[hardware]
probe = true             # init probes on startup (encode + decode)

[hardware.encoding]
enabled = true           # hardware encode: HLS + direct transcode
# "none" = auto-detect; or a device id from the detected list, e.g. "nvenc:0"
device = "none"

[hardware.decoding]
enabled = true           # hardware decode: trickplay sprites
# "none" = auto-detect (prefers the resolved encoding driver); or "vaapi:1"
device = "none"
```

These are runtime-editable in the admin settings UI (applied on restart). The
Hardware card lists the GPUs Mariner detects — by name and availability — and
you pick one from the driver dropdown; the device index is resolved by
Mariner (NVENC card index / VAAPI index into the detected `/dev/dri/renderD*`
nodes, so real machines expose `renderD128`+ and the host node number never
leaks into config). The startup log reports the result (`hardware encoding
unavailable:` means whatever was selected wasn't usable and the CPU path is in
use).

**Choosing the mechanism is Mariner's job unless you say otherwise.** Leave
`device` at its `none` default with `enabled = true` and Mariner probes the
auto-detect candidates at startup — VAAPI first (AMD/Intel iGPU), then NVENC
— and uses the first that actually encodes a frame. An explicit device id
always overrides that. Hardware applies everywhere it can: HLS playback
encode, trickplay decode, AND the direct-transcode/download path.

### Hardware transcoding (VAAPI / AMD or Intel iGPU)

VAAPI covers AMD (Radeon iGPU/APU, e.g. your NAS) and Intel iGPUs on Linux.
The make-or-break pieces, in order:

1. **The container must mount the render node AND belong to its group.**
   Unlike NVENC (Container Toolkit), VAAPI just needs the device node passed
   through. Mariner runs as a non-root user (uid 1000), so `devices` alone is
   not enough — the render node (`/dev/dri/renderD*`) is group-writable
   (`crw-rw----`), so the process must also be a member of the owning group
   (`render`, usually gid 993; `video`, gid 44, covers the card node):

   ```yaml
   # docker-compose.yml
   services:
     mariner:
       image: ghcr.io/mariner-hq/mariner:latest
       devices:
         - /dev/dri:/dev/dri
       group_add:
         - "44"   # video
         - "993"  # render — the one VAAPI actually needs
       environment:
         - MARINER_HARDWARE__ENCODING__DEVICE=vaapi:0
   ```

   or `docker run --group-add 993 --device /dev/dri:/dev/dri …`. Mariner scans
   `/dev/dri` for `renderD*` nodes at startup and resolves a configured device
   index against them, so the host node number (`renderD128`) never leaks into
   config — `vaapi:0` names the first detected node. (`group_add` is Linux-only; on
   Docker Desktop / macOS it is a no-op and there is no iGPU passthrough
   anyway.)
2. **The runtime needs the VAAPI/QSV userspace.** The artifact is dynamically
   linked, so the app image installs `libva2 libva-drm2 mesa-va-drivers
   libdrm2` (AMD) and, on amd64, `libvpl2` + `intel-media-va-driver` (iHD) +
   `libmfx-gen1.2` (oneVPL runtime) for Intel. `libvpl2` alone is only the
   dispatcher — QSV needs the iHD media driver and the oneVPL implementation.
   The Intel packages are amd64-only, so the image gates them by `TARGETARCH`.
   Without the right driver the startup probe fails closed and transcoding
   runs in software even though the UI offers `vaapi`.
3. Verify with a real encode from inside the container:

   ```
   docker exec mariner ffmpeg -hide_banner -loglevel error \
     -vaapi_device /dev/dri/renderD128 \
     -f lavfi -i testsrc=duration=0.2:size=320x180:rate=30 \
     -vf format=nv12,hwupload -c:v h264_vaapi -frames:v 1 -f null -
   ```

   This mirrors Mariner's own init probe (device flag before `-i` + the
   `format=nv12,hwupload` surface upload that `h264_vaapi` requires — it only
   accepts VAAPI hardware surfaces).

### Hardware-accelerated trickplay generation

Trickplay sprite generation can offload video decode to a GPU or iGPU.
The decode driver lives in the same unified `[hardware]` block —
`[hardware.decoding]` (env `MARINER_HARDWARE__DECODING__*`), never under
`[trickplay]` (the old `[trickplay] hwaccel` fields are gone). `device =
"none"` (the default) auto-detects: Mariner prefers the resolved encoding
driver when it passed its probe, else probes the decode candidates itself.
Available backends:

| Backend | Notes |
|---------|-------|
| `nvenc` | NVIDIA GPU (requires NVIDIA driver + CUDA) |
| `vaapi` | Intel/AMD iGPU on Linux (requires `/dev/dri/renderD128`) |
| `videotoolbox` | macOS hardware decode |
| `qsv` | Intel Quick Sync Video (runtime image ships `libvpl2`) |
| `vulkan` | Cross-platform Vulkan acceleration |

Docker: NVIDIA decode needs the NVIDIA Container Toolkit (same setup as
hardware transcoding). AMD/Intel iGPU decode uses VAAPI — mount the render
node with `devices: [/dev/dri:/dev/dri]` in compose (see VAAPI section
above).

On startup, Mariner validates the configured backend against ffmpeg and falls
back to software decode with a warning if validation fails. Per-file fallback
also applies: if hardware decode fails for a specific file, that file is
retried in software.

### Image size

The runtime deliberately keeps every image layer small: GHCR accepts large
blobs, but the static-ffmpeg swap was originally motivated by the 100MB
per-layer upload cap of the Cloudflare proxy in front of the old Gitea
registry (`413 Payload Too Large`), and staying lean keeps pull times
short. Measured on the current image (trixie-slim, amd64, ffmpeg 9.0.1):

- **ffmpeg + ffprobe** (dynamically linked, built in the `mariner-ffmpeg`
  repo) -- two separate COPY layers, ~33MB each on disk. Debian's apt ffmpeg
  was ~453MB in a single layer.
- **ffmpeg runtime libraries** (libass, libaom, Intel iHD + oneVPL, fonts) add
  ~27MB compressed over the previous artifact; the shared libraries replace
  what the previous static artifact embedded.
- **Whole image:** ~167MB compressed (~680MB on disk) after the 2026-11-28
  uplift, vs ~140MB compressed before it.

The ffmpeg artifact is built once by the `mariner-ffmpeg` repo's publish
workflow and pulled into the image via a `COPY --from` pass-through stage;
the app publish never recompiles it. The artifact image must exist before
the first publish (run the ffmpeg repo's workflow once manually).

---

## Path 2: Single binary (MAR-040)

The "download one file, run it" path for self-hosters who don't want
Docker. Release artifacts are versioned tarballs named
`mariner-v<VERSION>-<TARGET>.tar.gz`:

```
mariner-v0.1.0-x86_64-unknown-linux-musl.tar.gz
```

Each tarball contains: the `mariner` binary, `web/dist/` (the built web UI
-- served at `/` when the binary runs from the extraction directory),
`openapi/spec.json` (the machine-readable API contract, ADR-028), a
`README.txt` (quick-start + the ffmpeg requirement), and `LICENSE-MIT` /
`LICENSE-APACHE` (the dual license ships with every artifact).

**Verify checksums before running anything:**

```bash
curl -LO https://…/mariner-v0.1.0-x86_64-unknown-linux-musl.tar.gz
curl -LO https://…/SHA256SUMS.txt
sha256sum -c SHA256SUMS.txt
# → mariner-v0.1.0-x86_64-unknown-linux-musl.tar.gz: OK
```

Every artifact also has a sidecar `…tar.gz.sha256` with its individual
checksum. Tarballs are not signed yet (ADR-029 keeps release assembly in
`scripts/release.sh`; the image and SBOM assets are keyless-signed in CI --
§Release integrity).

### Supported targets

| Target | Type | Notes |
|---|---|---|
| `x86_64-unknown-linux-musl` | **static** (true single-file) | primary target -- zero runtime lib deps on the Rust side |
| `aarch64-unknown-linux-musl` | **static** | ARM64 (Raspberry Pi 4/5, etc.) -- needs a cross toolchain |
| `x86_64-unknown-linux-gnu` | dynamic | the host build; same target the Docker image uses |
| `x86_64-apple-darwin` / `aarch64-apple-darwin` | macOS | build on a macOS host (`--targets`); musl does not apply |

The musl builds are statically linked on the Rust side (SQLite included)
-- the binary itself needs no system libs. They still need ffmpeg/ffprobe
installed, per the decision below.

### Building a release

```bash
# Host target + the Linux musl matrix, smoke-tested, checksummed:
bash scripts/release.sh

# A specific version / targets:
bash scripts/release.sh --version 0.2.0 --targets x86_64-unknown-linux-musl

# Skip the host smoke tests / release-notes step (CI or iteration):
bash scripts/release.sh --skip-smoke --skip-notes
```

What the script does: reads the version from `crates/mariner/Cargo.toml`
(single source of truth), builds each requested target (auto-`rustup
target add`), packages the tarball, **smoke-tests the host build by
actually running it** (serves `/api/v1/health`, scans a fixture library,
verifies the missing-ffmpeg error fires cleanly), and writes
`dist/RELEASE_NOTES.md` + `dist/SHA256SUMS.txt`.

**Prerequisites per target:** the host gnu build needs only system gcc;
`*-musl` targets need `musl-gcc` (Debian/Ubuntu `musl-tools`) **or**
`cross` (`cargo install cross`, Docker-based -- recommended for
`aarch64`). Targets whose toolchain is missing are **skipped with a clear
warning**, not silently misbuilt.

**Cutting a release** (order matters, manual for now):

1. Move the `## [Unreleased]` entries in `CHANGELOG.md` under a new
   `## [X.Y.Z] — YYYY-MM-DD` heading (Keep a Changelog format; the heading
   text must match `## [X.Y.Z]` exactly -- the publish workflow extracts that
   section as the GitHub release body).
2. `bash scripts/release.sh --version X.Y.Z` → tarballs, checksums, notes in
   `dist/`.
3. `git tag vX.Y.Z && git push origin vX.Y.Z`. The tag runs
   `publish.yml`, which attaches the SBOM, its checksums, and the keyless
   signatures to the GitHub release (creating it from the CHANGELOG section
   when it does not exist yet).
4. Upload the tarballs + `SHA256SUMS.txt` from `dist/` to that release.

Step 2's tarballs are not built in CI (ADR-029), so the release stays
incomplete until step 4 -- CI never publishes a binary it did not build.
If `CHANGELOG.md` has no section for the tag, the workflow falls back to
GitHub's generated notes rather than failing.

### Running the single binary

```bash
# ffmpeg/ffprobe must be on PATH (see below)
./mariner                      # uses ./mariner.toml if present, else defaults
./mariner /path/to/mariner.toml
# config also via MARINER_* env vars -- see crates/core/src/config/
```

The web UI is served at `/` automatically when `web/dist/` sits next to the
binary (it does, inside the release tarball). When the directory is missing
the server logs a warning at startup and `/` 404s -- a source build that
skips the frontend gets this warning until `cd web && pnpm install && pnpm
run build` is run.

### Current limits (v1, documented)

- **No auto-update.** Updating = download the new tarball, verify
  checksums, swap the binary.
- **No package-manager distribution** (apt/homebrew/…). Possible future
  task.
- **No ARM-vendored ffmpeg here** -- the ARM64 *binary* is supported, but
  ffmpeg on an ARM host is still your install.
- **Signing**: SHA-256 checksums only in v1; GPG signing needs a
  release-key decision.

---

## The ffmpeg decision: why it is not bundled

**ffmpeg and ffprobe are a required separate install for the single-binary
path. Mariner will not start without them, and it tells you so in plain
language at startup.** The Docker image bundles them.

Why not vendor ffmpeg builds in the binary? Two reasons, both
deliberate:

1. **Licensing.** Mariner is dual-licensed MIT / Apache-2.0 (ADR-007,
   MAR-042). Shipping a GPL ffmpeg build in the same artifact would make
   the *bundle as a whole* GPL -- incompatible with the project's
   licensing intent. Maintaining a custom LGPL-only ffmpeg build is a
   real, ongoing maintenance burden (security releases, build matrix
   upkeep, feature drift). Both are costs the project chose not to take
   on.
2. **It already exists elsewhere.** The Docker image bundles a dynamically
   linked ffmpeg built from upstream source (in the separate
   [`mariner-ffmpeg`](https://github.com/mariner-hq/mariner-ffmpeg) repo,
   published to GHCR) -- that is the "batteries included" path. The single
   binary is explicitly the "you manage your own system dependencies" path.

If you want the ffmpeg install handled for you, use the Docker image.

### Installing ffmpeg

FFmpeg publishes source only; prebuilt packages are linked from the
official [FFmpeg download page](https://ffmpeg.org/download.html)
(verified 2026-08-04 -- Debian/Ubuntu/Fedora official packages, Windows
builds from gyan.dev and BtbN, static macOS builds). Most systems:

- **Debian / Ubuntu:** `sudo apt install ffmpeg` (this is the same package
  the Docker image uses, per its `Dockerfile`)
- **Any other OS:** follow the links on https://ffmpeg.org/download.html

Install ffprobe too -- on Debian-family systems it ships in the same
`ffmpeg` package.

### Startup behavior

On every start, Mariner checks that `ffmpeg` and `ffprobe` resolve on
`PATH` (`mariner_core::external`). If either is missing it prints a
plain-language banner naming the missing tools and the install options,
then exits non-zero -- instead of panicking or failing cryptically on the
first probe/transcode/subtitle request.

---

## Backups and recovery

Back up the database from the admin UI (`/admin/backups`) or
`POST /api/v1/backups`; a restore is a full-DB rollback applied on the next
restart (it writes a marker, so a restart is required). Both deployment paths
store the DB under the `data` volume/path.

The operator procedure — RPO/RTO, creating and verifying a backup, the
restart-required marker, corrupt-DB recovery, rollback-without-down-migrations,
and verification with `GET /api/v1/health/ready` + `PRAGMA quick_check` — is in
the [database recovery runbook](runbook/recovery.md).

---

## Remote access

No built-in relay service. Put Traefik, Caddy, nginx, or cloudflared in
front of either deployment path exactly as documented in
[`docs/remote-access.md`](remote-access.md) -- remember
`MARINER_SERVER__TRUSTED_PROXIES` (Docker bridge gateway `172.17.0.1`
when proxying from another container) and `MARINER_SERVER__PUBLIC_URL`
when the proxy terminates TLS.

## Current limits (both paths)

- **No scan trigger in v1.** The server does not scan on startup and has
  no scan endpoint yet, so a fresh deployment has an empty library until
  populated externally (the `mariner-bench` harness, future trigger-scan
  endpoint). The scan → enrich → stream flow is exercised by the test
  suite and bench on the host. This is a server gap, not a deployment one.
- **No Kubernetes manifests / Helm charts in v1** -- the image is plain
  Docker; compose/stack users can wrap it themselves.
