---
id: 069
title: "Playback serving — three-way plan, remux cache, HLS session lifecycle, audio passthrough & output codec"
area: backend
date: 2026-10-04
status: accepted
enforced_by:
  - crates/core/src/services/media/playback.rs
  - crates/core/src/services/media/transcode/pump/tests.rs
---

# ADR-069: Playback serving — three-way plan, remux cache, HLS session lifecycle, audio passthrough & output codec

## Rule

Playback is a three-way ladder — **direct play → remux (Direct Stream) →
transcode** — decided once in core (`StreamService::serving_plan`) and mapped
to HTTP by a thin `/stream` handler. `MediaServePlan` = `Direct` |
`RemuxComplete` (Range-able fMP4) | `RemuxGrowing` (chunked growing file) |
`Transcode`.

- **Decision lives in core (ADR-022):** direct when the browser plays the
  source; remux when the codecs play but the container doesn't; everything
  else — unplayable codecs, `.failed` tombstone, no probe — transcodes. No
  HTTP types cross into `core`.
- **ADR-021 exception:** `RemuxRunner::remux` takes
  `tokio_util::sync::CancellationToken` — tokio-util is transport-neutral
  async plumbing, already a core dependency; a bespoke type would add
  ceremony.
- **Remux cache:** `<cache_dir>/<item_id>/<mtime>-<size>-<start_seconds>[-a<index>].mp4`.
  Explicit audio requires mapping even for playable containers; remux compatible
  codecs, otherwise transcode. Media time zero is the fast-seek anchor.
- **Stream-then-finalize (WI-5 v2):** first play streams the growing file
  (chunked); the same URL flips to Range serving when the `.done` marker
  appears (player polls HEAD). Stale partials (file, no marker, no job) are
  deleted and re-run. A re-anchor or audio switch cancels only abandoned
  producers for the same item. Active readers retain their producer; closing
  mid-growth keeps the job (rewatch cache-hit).
- **`.failed` tombstone → transcode** (no doomed ffmpeg re-spawn per request);
  swept on a ~1 h TTL cadence so transient failures retry.
- **Guests consume, never build:** a guest stream uses existing cache entries
  but never spawns a remux (`may_build=false` — a share link must not mint
  cache files or drive ffmpeg churn); falls back to transcode (rate-limited
  120/min); per-item anchor cap (newest 3) bounds disk growth.
- **`[remux]` config:** `cache_dir` (`./data/remux`), `max_concurrent` (2),
  `ttl_seconds` (7 d). An in-flight map dedupes concurrent first-requests.
- **Pause watchdog (MAR-124):** no `.ts` request for `pause_grace_seconds`
  (20 s) → SIGSTOP the transcode (5 s tick); the next segment request SIGCONTs
  it. Playlist polls deliberately don't count. `-hls_list_size 0` segments
  are immutable, so a mid-write SIGSTOP can never serve a partial.
- **Slot semantics (M5):** a SUSPENDED transcode RELEASES the global +
  per-user permits (a paused tab must not pin the single slot), re-acquired
  (bounded 5 s) before SIGCONT. Abandoned paused sessions are torn down after
  `teardown_grace_seconds` (180 s).
- **Completed-session reaping (Fix D/E/B):** the session task outlives the
  transcode; a completed session's dir is reaped after teardown grace;
  `end_session` removes the dir itself; teardown drops segment + source page
  caches first.
- **Streaming-session lifecycle (R3a–e):** producers are refcounted by
  `(scope, item, source mtime+size, start, ladder, audio, codec)` — a second
  start attaches and replays the current playlist, and the producer stops at
  refcount 0 after a 3 s last-reader grace (party rooms stay presence-owned,
  scope keeps solo/guest/party producers apart). The task fails the session on
  a source mtime/size change (5 s poll); `.ts` is served only once closed
  (`temp_file` + tier-playlist reference); each session admits 4 concurrent
  segment bodies and aborts a body the client stops draining after 10 s.
  Detail: `docs/architecture.md`.
- **Audio passthrough (MAR-127):** when the primary codec is in
  `hls.audio_passthrough_codecs` — **empty by default** (desktop Chrome's MSE
  has no AC-3; opt-in for Safari/TV apps) — the ladder emits `-c:a copy` per
  variant instead of 128k AAC; dts/truehd stay AAC and `CODECS` advertises the codec.
- **Output video codec (MAR-128):** `hls.output_video_codec` = `h264`
  (default) / `hevc` / `av1`; HEVC/AV1 are hardware-only, per-codec-probed
  startup, fail-closed to H.264 (MAR-125); `hls.full_gpu_ladder` retries down to
  the CPU chain then software.
- **Lifecycle supervisor (MAR-268/269/275, 2026-12-18):** completed outputs
  stay attachable by share key; video-only ladders, two-signal stall reaping,
  pacing/disk budgets and bounded re-mint follow `[hls]` limits.
- **Shared streaming lifecycle (MAR-260/262/279, 2026-12-18):** the shared
  `[streaming]` settings own the acquire/startup/stall deadlines and direct-transcode
  cap; core `TranscodeLease` holds the slot/stderr/watchdog, remux shares the tracker.
- **Backpressure (MAR-443/197):** each blocked direct send uses the stall duration as a drain deadline. Shutdown and errors release capacity without a body poll.
  The web player retries a failed native source once via HLS at the content position, waiting for Play if paused.
- **HDR tone mapping (MAR-218, 2026-12-19):** `streaming.tonemap_enabled` (default true) tone-maps HDR (PQ/HLG)→BT.709 SDR for HLS, direct `/stream`, and prepared downloads; an additive `hdr=true` opts into 10-bit HDR/10-bit SDR (HEVC/AV1 only, hardware-only for streaming via `hls.hdr_output_video_codec`, software allowed for downloads), falling back to SDR when capability is unavailable; responses report delivered mode. Probe fields are additive (`PROBE_VERSION = 2`) and the web toggle is explicit + capability-gated; DOVI profile 5/7 and trickplay tone-mapping are deferred. Detail: `docs/architecture.md`.

## Enforcement

- `crates/core/src/services/media/playback.rs` — the tests that prove this decision.
- `crates/core/src/services/media/transcode/pump/tests.rs` — full-queue deadline and slow-reader progress tests.
