# Trickplay — Seek-Bar Thumbnail Previews

Status: **Shipped** (MAR-044, v2 complete 2026-08-08)

## What it does

Generates sprite-sheet JPEGs from video files for hover/scrub
thumbnail previews in the player seek bar. Each media item gets one sprite sheet
and a JSON manifest mapping frame timestamps to grid positions.

## Architecture

```
Scan pipeline (orchestrator):
  Walk → Probe → Enrich → ScanCompleted     (trickplay is NOT part of a scan)

Generation feeds (never scan-driven):
  On-demand: client scrubs an item with no sprite → 404 → generate_on_demand
  Manual:    admin "Generate thumbnails now" (POST /admin/trickplay/generate)
                  ↓
           trickplay jobs on the shared QueueService (ADR-088)
```

Scans never enqueue trickplay tasks — probe/enrich stay fast and a first run
is never slowed by sprite generation (or the old partial 10-of-10k drop
behavior). Generation is fed by **on-demand** (first scrub of an item
404s and kicks off background generation for the next request) and the
**manual admin pass**. The DB is the durable queue: `trickplay_data` + probe
freshness reconstruct the pending set at any time.

### Queue-backed generation

- Each sprite is one `trickplay` job on the shared on-demand queue (ADR-088):
  `subject` = the media item id, dedupe key `trickplay:<item>` (active-scoped),
  and the job row carries the verdict, attempt history and cancellation.
- Policy: per-kind concurrency from `trickplay.max_concurrent`, a 12 h
  wall-clock cap so a wedged decoder cannot hold a permit forever, and boot
  recovery requeues an interrupted run. There is no automatic attempt budget:
  a permanently failing item is re-attempted by the next sweep or on-demand
  request instead of burning retries on a corrupt file.
- The handler publishes `TrickplayGenerated`, `TrickplayFailed` and
  `TrickplayBatchProgress` (every 10 items) on the in-process `EventBus`.
- Status snapshot available at `GET /api/v1/libraries/{id}/trickplay-status`
  (queue depth, total processed, generated, already-fresh, failed counts, and
  the most recent per-item failures — which items keep failing and why). The
  handler updates the counters; the failure ring is bounded (50) and
  in-memory — it resets on restart, the `jobs` table stays authoritative.

**Never blocks its producers.** On-demand and the admin sweep submit durable
queue rows and stop when the queue is full — dropped tasks are covered by
on-demand generation (serve-404) or a later manual pass. No request or scan
path ever waits on trickplay work.

**Polite and item-aware (2026-08-27, rebuilt on the queue 2026-11-29).** The
kind opts into the queue's politeness gate, which is evaluated against the
next claimable row: while a transcode session is live, background sprites are
parked without holding a worker slot — EXCEPT for the item being watched,
which is enqueued at `WATCHED_PRIORITY` and exempted, so the player's
5-second manifest poll (12 attempts) finds the preview during the first
watch. Parked work is never lost — it runs when playback ends (the queue
rechecks every 15 s). An item with an active job is never enqueued twice
(active-scoped dedupe key), so repeated on-demand 404s never pile up
duplicate full-file decodes.

### Manual generation pass (admin "generate thumbnails now")

`POST /api/v1/admin/trickplay/generate` (admin only) enqueues every probed
item missing a fresh sprite, optionally scoped to one library
(`{"library_id": "..."}`, absent/null = all). The **DB is the queue** — the
pass targets probed items with a video stream (audio-only items like music
can never generate a sprite, so they are excluded) that are present on disk
in a trickplay-enabled library with no `trickplay_data` row for the current
file mtime, so repeated passes are
idempotent (freshness-guarded) and survive restarts. The enqueue is a bounded
batch (500) through the shared queue: a full queue drops the overflow
rather than stalling the request, and the response reports the
truth (`total_pending` / `enqueued` / `dropped`). Permanently-failing items
(corrupt files, unsupported codecs) stay pending and are re-attempted each
pass — attribute them via the status endpoint's `recent_failures`. 503 when
trickplay is not configured; 422 on an unknown library id. The admin Scan
page offers this per library (row action) and across every library (header
action).

### TrickplayService

The service owns a `TrickplayRunner` (ffmpeg-backed, injectable for testing)
and the sprite cache directory. `generate_if_needed` checks a freshness guard
(`source_mtime` vs file mtime, same pattern as probing) before spawning ffmpeg.
On-demand self-healing (`generate_on_demand`) kicks in when a client requests
trickplay data that hasn't been generated yet — the request 404s, but background
generation is spawned so the next request succeeds.

### Data model

One `trickplay_data` row per media item (1:1), CASCADE on the FK. Stores the
sprite sheet path (relative to `cache_dir`), grid dimensions, an inline JSON
manifest, and `source_mtime` for freshness.

## Configuration

All fields live in the `[trickplay]` TOML section:

| Field | Type | Default | Env var |
|-------|------|---------|---------|
| `cache_dir` | `PathBuf` | `./data/trickplay` | `MARINER_TRICKPLAY__CACHE_DIR` |
| `interval_seconds` | `u32` | `10` | `MARINER_TRICKPLAY__INTERVAL_SECONDS` |
| `thumb_width` | `u32` | `320` | `MARINER_TRICKPLAY__THUMB_WIDTH` |
| `thumb_height` | `u32` | `180` | `MARINER_TRICKPLAY__THUMB_HEIGHT` |
| `tile_columns` | `u32` | `10` | `MARINER_TRICKPLAY__TILE_COLUMNS` |
| `jpeg_quality` | `u32` | `3` | `MARINER_TRICKPLAY__JPEG_QUALITY` |
| `max_concurrent` | `usize` | `2` | `MARINER_TRICKPLAY__MAX_CONCURRENT` |
| `ffmpeg_threads` | `u32` | `0` | `MARINER_TRICKPLAY__FFMPEG_THREADS` |
| `filter_threads` | `u32` | `0` | `MARINER_TRICKPLAY__FILTER_THREADS` |
| `enabled` | `bool` | `true` | `MARINER_TRICKPLAY__ENABLED` |
| `hwaccel_time_budget_secs` | `u64` | `60` | `MARINER_TRICKPLAY__HWACCEL_TIME_BUDGET_SECS` |

- `jpeg_quality`: ffmpeg `-q:v` value (2–31, lower = better quality, larger files).
- `max_concurrent`: number of parallel ffmpeg sprite-generation jobs.
- `ffmpeg_threads` / `filter_threads`: explicit per-job thread count, or `0` for
  auto. Auto is **cores ÷ `max_concurrent`, capped at 4 per job** — every
  concurrent job decoding the whole file would otherwise let each ffmpeg
  process claim every core and thrash the host. Set an explicit value to raise
  the per-job ceiling.
- `enabled`: globally enable/disable trickplay generation. When disabled, the
  service is not constructed and trickplay endpoints return 503.
- `hwaccel_time_budget_secs`: wall-clock budget for one hardware-accelerated
  job; a job at/over this degrades trickplay to software for the rest of the
  run (circuit-breaker). `0` disables the slowness guard.

## Performance & resource use (software decode)

Each generation job decodes the **entire video file** from start to finish
(the `fps=1/N` filter samples a frame every N seconds but must decode every
frame to get there), so `max_concurrent` jobs are `max_concurrent` full
software decodes running at once. On a NAS without hardware decode this is
inherently slow — minutes to hours per movie depending on resolution and codec.

Practical guidance:

- **Prefer hardware decode** (`[hardware.decoding] device = "vaapi:0"` /
  `"qsv:0"` / `"videotoolbox:0"` / `"nvenc:0"`, or leave it on auto-detect)
  when the host has an iGPU/GPU — this is the
  difference between minutes and hours for a library.
- Keep `max_concurrent` modest for software decode (2–4 is a sane range).
  Auto threading already divides cores across jobs (see above), so a wide
  pool degrades gracefully, but each job still has to decode a whole file.
- **A sprite appears only when a job finishes its full pass** — the `tile`
  filter writes the JPEG at end-of-file. A zero-sprite status after a few
  minutes is normal for long movies; watch the generation counters
  (`total_processed`/`generated`) via `GET /api/v1/libraries/{id}/trickplay-status`
  instead of the sprite cache.
- Long films benefit from a larger `interval_seconds` (fewer frames, smaller
  tile canvas): a 3-hour movie at 10s interval yields 1080 frames ≈ 100 MB
  of sprite canvas per job.

## Hardware acceleration

Trickplay can offload video decode to a GPU or iGPU. The decode driver is
**not** configured here anymore — it lives in the unified `[hardware]` block
(`[hardware.decoding]`, `MARINER_HARDWARE__DECODING__*`), the same block that
owns encoding for HLS/transcode. Trickplay reads `hardware.decoding`
(`"none"` = software decode; `"nvenc:0"` / `"vaapi:1"` = a specific detected
device; auto-detect prefers the resolved encoding driver). The admin Settings
→ Hardware card lists the detected GPUs by name and availability, so you pick
a GPU instead of typing a mechanism + device index.

Available decode backends:

| Driver | ffmpeg flags | Platform |
|--------|-------------|----------|
| `none` | (none — software decode) | All (default) |
| `nvenc` | `-hwaccel cuda -hwaccel_output_format cuda` | NVIDIA (requires driver + CUDA) |
| `vaapi` | `-hwaccel vaapi -hwaccel_output_format vaapi -vaapi_device /dev/dri/renderD128` | Intel/AMD Linux |
| `videotoolbox` | `-hwaccel videotoolbox` | macOS |
| `qsv` | `-hwaccel qsv -hwaccel_output_format qsv` | Intel Quick Sync Video |
| `vulkan` | `-hwaccel vulkan` | Cross-platform |

Startup validation: if the configured decode driver is not software, the server
validates that ffmpeg supports the requested backend at startup. If validation
fails, the server logs a warning and falls back to software decode — it does not
refuse to start.

Per-file fallback: if hardware decode fails for a specific file during
generation, the worker falls back to software decode for that one file (the same
pattern as probe self-healing in MAR-021).

Docker: GPU passthrough for trickplay uses the same NVIDIA Container Toolkit
setup as hardware transcoding — see `docs/deployment.md`.

## Domain events

The job handler publishes three event types over the in-process `EventBus`:

| Event | Payload | When |
|-------|---------|------|
| `TrickplayGenerated` | `item_id`, `library_id`, `frame_count`, `elapsed_ms`, `hwaccel_used` | Per item after successful generation |
| `TrickplayFailed` | `item_id`, `library_id`, `reason` | Per item when ffmpeg fails |
| `TrickplayBatchProgress` | `library_id`, `done`, `total`, `generated`, `already_fresh`, `failed` | Every 10 processed jobs |

Events are broadcast to admin-audience SSE subscribers
(`GET /api/v1/events`), persisted to the activity feed, and forwarded to
configured webhooks.

## API

| Endpoint | Method | Description |
|----------|--------|-------------|
| `/api/v1/items/{id}/trickplay` | GET | Manifest JSON: sprite URL, grid dimensions, per-frame timestamp→position map. 404 if not generated; self-healing kicks off background generation. |
| `/api/v1/items/{id}/trickplay/sprite.jpg` | GET | Sprite sheet JPEG with `Cache-Control: public, max-age=86400`. |
| `/api/v1/libraries/{id}/trickplay-status` | GET | Generation status snapshot: queue depth, total processed, generated, already-fresh, failed. |
| `/api/v1/admin/trickplay/generate` | POST | Manual "generate now" pass — enqueue every probed item missing a fresh sprite (optional `library_id` scope). Admin only. Returns `total_pending` / `enqueued` / `dropped`. |

All trickplay endpoints return 503 when trickplay is not configured
(`[trickplay] enabled = false` or the section is absent).

## Upgrade notes

- **v1 → v2 (2026-08-08):** Trickplay generation is now fully decoupled from
  the scan pipeline. After upgrading, existing trickplay data continues to work
  — no migration needed. The first scan after upgrade will complete faster
  because it no longer waits for trickplay generation; sprites populate
  asynchronously via the shared job queue.
- The `[trickplay]` section gained new fields: `jpeg_quality`, `max_concurrent`,
  `ffmpeg_threads`, `filter_threads`, `enabled`. All have reasonable defaults —
  no config changes required for existing deployments.
- **Unified `[hardware]` block (2026-08-27):** hardware decode is no longer
  configured under `[trickplay]`. The `hwaccel`/`hwaccel_device` fields (and
  their `MARINER_TRICKPLAY__HWACCEL*` env vars) are gone — set
  `[hardware.decoding]` instead (env `MARINER_HARDWARE__DECODING__*`). A
  trickplay config that still sets `hwaccel` is ignored (unknown keys are
  dropped by the TOML parser); the effective decode driver comes from
  `hardware.decoding` (auto-detect by default, which prefers the resolved
  encoding driver).
- The status endpoint (`/api/v1/libraries/{id}/trickplay-status`) is new in v2.
