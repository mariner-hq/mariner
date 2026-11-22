# Downloads

Two ways to save a media item, both from the item page.

## Original file

`GET /api/v1/items/:id/download/original` streams the source file as an
attachment with full Range support. Nothing is transcoded or cached, and
playability on the destination device is irrelevant — it is a byte-exact save.
Authorization is the same as every item read: library grant + parental ceiling
(a hidden item is the same 404 as a missing one).

## Prepared copy

`POST /api/v1/items/:id/download` returns **202** and creates:

- a `downloads` row (rendition, device/session provenance, an admission
  estimate), and
- a `download_transcode` job on the on-demand queue.

The worker transcodes to `{id}.part.{ext}`, reports progress from
`ffmpeg -progress` (media microseconds + speed), and renames on success. A
partial file is never served; `/downloads/:id/file` is **409** until ready.

### Admission

Before enqueue: estimate = `duration × (video kbps + 128) / 8 × 1.15`
(floor 200 MiB), then a free-space preflight, the global `max_cache_bytes`
budget, and the per-user cap over ready + reserved bytes. The actual size is
re-checked at completion. An account may have at most
`downloads.max_in_flight_per_user` copies (default **4**, `0` = unlimited)
queued or preparing at once; an existing copy is still reused, and a fifth new
request is **429**, so one user cannot occupy the whole queue.

### Renditions

Quality comes from the source-aware HLS ladder. Video codec options are probed
against this build (`h264` always; `hevc`/`av1` when the GPU or a software
encoder can produce them) and the container follows the codec (mp4/webm, with
AAC audio for MP4 and Opus for WebM — the only pairing the WebM muxer accepts).
**Encoding uses the resolved `[hardware] encoding` mechanism** — the same
NVENC/VAAPI/QSV/VideoToolbox decision as HLS, verified per codec at boot — and
falls back to the software encoder for a codec the device cannot encode; the
dialog marks a GPU-encoded choice. Burn-in uses an existing subtitle track. The
same rendition for the same user+item is deduped: an active job is returned, a
live ready artifact is reused.

### Lifecycle

`queued` → `preparing` → `ready`, or `failed`/`cancelled`. A download parked
because a live transcode is running shows **waiting** (the queue holds no worker
slot while parked, and proceeds after a grace period). Cancel stops the worker;
retry reuses the same row and keeps its attempt history. Retention is
`ready_at + downloads.ttl_seconds`; expired rows (their jobs cancelled),
crash orphans, stale `.part.` files and final artifacts no row references are
swept by the maintenance pass, which also evicts the oldest ready copies when
the global `max_cache_bytes` budget is exceeded. The sweeps only ever touch
files matching this service's own `{id}.{ext}` / `{id}.part.{ext}` names, so a
misconfigured cache directory cannot lose unrelated files.

### Limits (`[downloads]`)

`max_concurrent`, `threads`, `max_bytes_per_user`, `min_free_bytes`,
`max_cache_bytes`, `max_in_flight_per_user` — all editable from
**Admin → Settings → Downloads** (byte caps are entered in GiB) and applied on
restart. Politeness (defer during
playback), the 12 h run cap and the retry/interruption budgets are part of the
job's queue policy. The global one-off cap is `[jobs] max_concurrent`, in the
**Job queue** settings card.
