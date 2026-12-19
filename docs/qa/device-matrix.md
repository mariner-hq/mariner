# Device and playback acceptance matrix

This is the checked-in engineering record of real playback evidence for Mariner
server and the in-repo web client. External client apps (iOS, macOS, tvOS and
third-party TV apps) are out of scope for this repo's matrix; when they are
tested they are recorded in `mariner-docs` or the org-level client docs.

Every cell starts **UNTESTED**. A cell is updated to the latest recorded
**PASS**, **FAIL**, or **BLOCKED** result; the full append-only history lives
in [`device-matrix/results.jsonl`](device-matrix/results.jsonl). Every result
carries the server version, server commit, server hardware, and client app/OS
version, so evidence from different builds is never mixed silently.

## Server / transcode matrix

Rows are the server hardware/transcode target; columns are the feature or
media characteristic. Each cell records the latest result.

| Hardware | direct | remux | hls | hevc-10bit | hdr-pq | subtitles-srt | subtitles-pgs | audio-ac3 | audio-eac3 | audio-dts | markers-trickplay | concurrent-sessions |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `software` (CPU) | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `amd-vaapi` (local AMD iGPU) | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `intel-vaapi-qsv` (NAS Intel iGPU) | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `nvidia-nvenc-nvdec` (RTX 5090) | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `macos-videotoolbox` (when available) | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |

## Client / device playback matrix

Rows are the client device/application; columns are the media characteristic.
Desktop rows record the OS in `app_version` (macOS, Windows, Linux) rather than
splitting OS rows.

| Device | direct | remux | hls | hevc-10bit | hdr-pq | subtitles-srt | subtitles-pgs | audio-ac3 | audio-eac3 | audio-dts |
|---|---|---|---|---|---|---|---|---|---|---|
| `chrome-desktop` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `edge-desktop` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `firefox-desktop` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `safari-desktop` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `android-chrome` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `android-tv-chromecast` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `android-tv-shield` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `samsung-tizen` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `lg-webos` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `apple-tv-swiftfin` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `apple-tv-infuse` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `android-findroid` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |
| `ios-safari` | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED | UNTESTED |

## Cell ids

- `direct` — native direct play (`/api/v1/items/{id}/stream`)
- `remux` — MKV → fMP4 remux cache
- `hls` — HLS transcode ladder (software or selected hardware backend)
- `hevc-10bit` — 10-bit HEVC source
- `hdr-pq` — HDR PQ source (preserve or tone-map as the client requires)
- `subtitles-srt` — SRT text subtitle conversion/selection
- `subtitles-pgs` — PGS bitmap subtitle burn-in
- `audio-ac3` / `audio-eac3` / `audio-dts` — audio track handling (direct/passthrough or transcode as applicable)
- `markers-trickplay` (server) — intro/credits markers and trickplay generation
- `concurrent-sessions` (server) — multiple concurrent HLS/transcode sessions and cleanup

## Check definitions

### Client cells

A short pass requires all five checks to be `pass`:

- `start_under_5s` — cold start under 5 seconds
- `seek_10s_60s` — ±10 s and ±60 s seeks land correctly
- `pause_resume` — pause ≥ 30 s then resume without desync
- `error_state_honest` — a failure shows an error, never a spinner or black frame
- `no_orphan_ffmpeg` — no ffmpeg child remains after close or error

A representative long soak (`no_desync_30min`: 30 minutes continuous, no A/V
drift) runs only on one representative desktop browser and one representative
mobile/TV per release, not on every cell. When recorded on a pass it must be
`pass`.

### Server cells

A short pass requires all five checks to be `pass`:

- `session_ok` — the stream/HLS/transcode session starts and delivers media
- `output_shape_ok` — output container/codec/stream shape matches the cell
- `feature_behavior_ok` — HDR/subtitle/audio/marker/concurrency behavior is as expected for the cell
- `no_orphan_ffmpeg` — no ffmpeg child remains after cleanup
- `cleanup_ok` — session/segment/cache cleanup leaves no unexpected residue

## Sample set

Samples are selected from the human's NAS main library. They are referenced by
characteristic and title/relative path here; no media files are committed to
this repo.

| Characteristic | Selected sample (title — relative path) | Status |
|---|---|---|
| Direct / remux / HLS baseline | to select from NAS main library | pending |
| HDR PQ | to select from NAS main library | pending |
| 10-bit HEVC | to select from NAS main library | pending |
| PGS bitmap subtitle | to select from NAS main library | pending |
| SRT text subtitle | to select from NAS main library | pending |
| AC3 audio | to select from NAS main library | pending |
| EAC3 audio | to select from NAS main library | pending |
| DTS audio | to select from NAS main library | pending |

## Recording results

Record one result per run with the checked-in helper:

```bash
scripts/record-device-result.sh --matrix client --device chrome-desktop \
  --app "Chrome 142 (macOS 15.1)" \
  --server-version 0.4.0 --server-commit <sha> \
  --server-hardware "NAS Intel iGPU" \
  --cell hls --result pass --evidence "logs/run-id" \
  --start pass --seek pass --pause pass --error-state pass --no-orphan pass

scripts/record-device-result.sh check
scripts/record-device-result.sh list
```

Update the table cell above to the latest result after recording. Keep
`results.jsonl` append-only; invalid lines fail `check`.
