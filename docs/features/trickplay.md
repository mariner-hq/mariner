# Trickplay — Seek-Bar Thumbnail Previews

Status: **Shipped** (MAR-044, v2 complete 2026-08-08)

## What it does

Generates sprite-sheet JPEGs from video files during library scans for hover/scrub
thumbnail previews in the player seek bar. Each media item gets one sprite sheet
and a JSON manifest mapping frame timestamps to grid positions.

## Architecture

```
Scan pipeline (orchestrator):
  Walk → Enrich → Probe → ScanCompleted
                  ↓
           enqueue TrickplayTask(item_id, path, mtime)
                  ↓
           TrickplayWorkerPool (background, non-blocking)
```

The scan pipeline walks the filesystem, enriches metadata, probes technical
info, then **enqueues** trickplay tasks into a background worker pool. The scan
completes immediately after probing — trickplay generation is fully decoupled.

### TrickplayWorkerPool

- Spawns N persistent tokio tasks (one per concurrency slot, configured via
  `trickplay.max_concurrent`), each pulling from a shared `mpsc` channel.
- Acquires a semaphore permit before launching ffmpeg (bounded by
  `max_concurrent`).
- Publishes domain events per item: `TrickplayGenerated`, `TrickplayFailed`,
  and `TrickplayBatchProgress` (every 10 items).
- Status snapshot available at `GET /api/v1/libraries/{id}/trickplay-status`
  (queue depth, total processed, generated, already-fresh, failed counts).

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
| `hwaccel` | `String` | `"none"` | `MARINER_TRICKPLAY__HWACCEL` |
| `hwaccel_device` | `u32` | `0` | `MARINER_TRICKPLAY__HWACCEL_DEVICE` |

- `jpeg_quality`: ffmpeg `-q:v` value (2–31, lower = better quality, larger files).
- `max_concurrent`: number of parallel ffmpeg sprite-generation jobs.
- `ffmpeg_threads` / `filter_threads`: explicit per-job thread count, or `0` for
  auto. Auto is **cores ÷ `max_concurrent`, capped at 4 per job** — every
  concurrent job decoding the whole file would otherwise let each ffmpeg
  process claim every core and thrash the host. Set an explicit value to raise
  the per-job ceiling.
- `enabled`: globally enable/disable trickplay generation. When disabled, the
  service is not constructed and trickplay endpoints return 503.
- `hwaccel`: selects the hardware decode backend.
- `hwaccel_device`: device index for multi-GPU setups (0 = first device).

## Performance & resource use (software decode)

Each generation job decodes the **entire video file** from start to finish
(the `fps=1/N` filter samples a frame every N seconds but must decode every
frame to get there), so `max_concurrent` jobs are `max_concurrent` full
software decodes running at once. On a NAS without hardware decode this is
inherently slow — minutes to hours per movie depending on resolution and codec.

Practical guidance:

- **Prefer hardware decode** (`[trickplay] hwaccel = "vaapi"`/`qsv`/
  `videotoolbox`/`nvenc`) when the host has an iGPU/GPU — this is the
  difference between minutes and hours for a library.
- Keep `max_concurrent` modest for software decode (2–4 is a sane range).
  Auto threading already divides cores across jobs (see above), so a wide
  pool degrades gracefully, but each job still has to decode a whole file.
- **A sprite appears only when a job finishes its full pass** — the `tile`
  filter writes the JPEG at end-of-file. A zero-sprite status after a few
  minutes is normal for long movies; watch the worker pool counters
  (`total_processed`/`generated`) via `GET /api/v1/libraries/{id}/trickplay-status`
  instead of the sprite cache.
- Long films benefit from a larger `interval_seconds` (fewer frames, smaller
  tile canvas): a 3-hour movie at 10s interval yields 1080 frames ≈ 100 MB
  of sprite canvas per job.

## Hardware acceleration

Trickplay can offload video decode to a GPU or iGPU via the `hwaccel` config
field. Available backends:

| `hwaccel` value | ffmpeg flags | Platform |
|-----------------|-------------|----------|
| `none` | (none — software decode) | All (default) |
| `nvenc` | `-hwaccel cuda -hwaccel_output_format cuda` | NVIDIA (requires driver + CUDA) |
| `vaapi` | `-hwaccel vaapi -hwaccel_output_format vaapi -vaapi_device /dev/dri/renderD128` | Intel/AMD Linux |
| `videotoolbox` | `-hwaccel videotoolbox` | macOS |
| `qsv` | `-hwaccel qsv -hwaccel_output_format qsv` | Intel Quick Sync Video |
| `vulkan` | `-hwaccel vulkan` | Cross-platform |

Startup validation: if the configured `hwaccel` value is not `none`, the server
validates that ffmpeg supports the requested backend at startup. If validation
fails, the server logs a warning and falls back to software decode — it does not
refuse to start.

Per-file fallback: if hardware decode fails for a specific file during
generation, the worker falls back to software decode for that one file (the same
pattern as probe self-healing in MAR-021).

Docker: GPU passthrough for trickplay uses the same NVIDIA Container Toolkit
setup as hardware transcoding — see `docs/deployment.md`.

## Domain events

The worker pool publishes three event types over the in-process `EventBus`:

| Event | Payload | When |
|-------|---------|------|
| `TrickplayGenerated` | `item_id`, `library_id`, `frame_count`, `elapsed_ms`, `hwaccel_used` | Per item after successful generation |
| `TrickplayFailed` | `item_id`, `library_id`, `reason` | Per item when ffmpeg fails |
| `TrickplayBatchProgress` | `library_id`, `done`, `total`, `generated`, `already_fresh`, `failed` | Every 10 processed items |

Events are broadcast to SSE subscribers (`GET /api/v1/events`), persisted to
the activity feed, and forwarded to configured webhooks.

## API

| Endpoint | Method | Description |
|----------|--------|-------------|
| `/api/v1/items/{id}/trickplay` | GET | Manifest JSON: sprite URL, grid dimensions, per-frame timestamp→position map. 404 if not generated; self-healing kicks off background generation. |
| `/api/v1/items/{id}/trickplay/sprite.jpg` | GET | Sprite sheet JPEG with `Cache-Control: public, max-age=86400`. |
| `/api/v1/libraries/{id}/trickplay-status` | GET | Worker pool status snapshot: queue depth, total processed, generated, already-fresh, failed. |

All trickplay endpoints return 503 when trickplay is not configured
(`[trickplay] enabled = false` or the section is absent).

## Upgrade notes

- **v1 → v2 (2026-08-08):** Trickplay generation is now fully decoupled from
  the scan pipeline. After upgrading, existing trickplay data continues to work
  — no migration needed. The first scan after upgrade will complete faster
  because it no longer waits for trickplay generation; sprites populate
  asynchronously via the background worker pool.
- The `[trickplay]` section gained new fields: `jpeg_quality`, `max_concurrent`,
  `ffmpeg_threads`, `filter_threads`, `enabled`, `hwaccel`, `hwaccel_device`.
  All have reasonable defaults — no config changes required for existing
  deployments.
- The status endpoint (`/api/v1/libraries/{id}/trickplay-status`) is new in v2.
