# Device & Client Streaming Matrix (T10)

The recordable coverage plan for real-device playback. It answers one
question: **which device/client combinations have actually been proven to play
Mariner content, on which path, at which server commit?**

This doc is the format and the honest current state. **It is not a claim that
anything passed.** No result has been recorded yet: `0 pass`, `0 fail`. The
matrix below is `not-run` or `blocked` in every cell.

- Authored against `f815f2fb` (`feat/production-excellence`), 2026-11-29.
- Machine-readable results: [`device-matrix/results.jsonl`](device-matrix/results.jsonl)
  (empty today — that is the honest state).
- Recording helper: `scripts/record-device-result.sh`.
- Related: [streaming capabilities](../streaming-capabilities.md) is the
  reference for the decision layer; [streaming validation](streaming-validation.md)
  records how its claims were derived; [subtitles](subtitles.md) covers the
  text/bitmap split.

## Coverage matrix

Status legend:

| Token | Meaning |
|---|---|
| `NR` | **not run** — the cell is testable, but nobody has recorded a result |
| `B` | **blocked** — the cell cannot be exercised until the footnoted dependency changes |
| `P` | **pass** — a validated record exists in `results.jsonl` with all six checks passing |
| `F` | **fail** — a validated record exists with at least one failing check |

There are no `P` or `F` cells today. Do not read `NR` as "works" and do not
read `B` as "broken" — both mean only that no evidence exists.

| Device (client) | direct | remux | HLS | HEVC | AV1 | Text subs | Burn-in | Audio tracks |
|---|---|---|---|---|---|---|---|---|
| Chrome (desktop, web player) | NR | NR | NR | NR | NR | NR | B¹ | B² |
| Edge (desktop, web player) | NR | NR | NR | NR | NR | NR | B¹ | B² |
| Firefox (desktop, web player) | NR | NR | NR | NR | NR | NR | B¹ | B² |
| Safari (desktop, web player) | NR | NR | NR | NR | NR | NR | B¹ | B² |
| Chrome (Android, web player) | NR | NR | NR | NR | NR | NR | B¹ | B² |
| Chromecast with Google TV (Android TV) | B⁴ | B⁴ | B⁴ | B⁴ | B⁴ | B⁴ | B¹ | B² |
| NVIDIA Shield (Android TV) | B³ | B³ | B³ | B³ | B³ | B³ | B¹ | B² |
| Samsung Tizen (built-in browser) | NR | NR | NR | NR | NR | NR | B¹ | B² |
| LG webOS (built-in browser) | NR | NR | NR | NR | NR | NR | B¹ | B² |
| Apple TV — Swiftfin | B³ | B³ | B³ | B³ | B³ | B³ | B¹ | B² |
| Apple TV — Infuse | B³ | B³ | B³ | B³ | B³ | B³ | B¹ | B² |
| Android — Findroid | B³ | B³ | B³ | B³ | B³ | B³ | B¹ | B² |

Counts: **42 not-run, 54 blocked, 0 pass, 0 fail** (12 devices × 8 cells).

¹ **Burn-in is not implemented for streaming.** The ffmpeg 9.0.1 artifact can
burn a subtitle into a **download** (`subtitles=` / libass, verified at the
mux level in [streaming-validation](streaming-validation.md)), but the HLS /
playback path does not burn subtitles in; that is MAR-159
(`.agents/tasks/TASKS.md`). Every burn-in cell is blocked until it ships.

² **Audio-track selection is not implemented.** The HLS ladder muxes one
shared audio stream; the player's audio tab is present but empty
(`web/src/features/player/components/PlayerShell.tsx`,
`web/src/features/player/lib/settings-options.ts`). MAR-053's audio half is
blocked on audio-index serving (`.agents/tasks/TASKS.md`). There is no
alternate track to select, so every audio-track cell is blocked.

³ **The Jellyfin-client path (C1) is not usable.** The adapter landed as a
library (`crates/compat-jellyfin`), but it is not mounted in `crates/mariner`
("Binary wiring" is a separate change), it does not mount remux or HLS, and
real clients call discovery endpoints it does not serve
(`crates/compat-jellyfin/README.md`, known gaps 2, 4, 5 and 9). Apple TV
(Swiftfin, Infuse), Android TV Jellyfin clients and Findroid are blocked until
C1 is wired, serves playback transport, and clients can log in and browse.
This is the "Jellyfin clients only once C1 is usable" condition.

⁴ **Chromecast has no client path.** There is no native Mariner TV app; the
Android TV Jellyfin app needs C1 (³), and the cast receiver / device pairing
work is MAR-052, not shipped. A sideloaded browser can reach the web UI, but
that is not a supported Chromecast target and does not validate this row.

The Samsung Tizen and LG webOS rows mean the **built-in browser**. Their
Jellyfin apps are separate Jellyfin clients and are blocked by C1 (³) like the
Apple TV and Findroid rows; they are not counted as testable here.

## Cell definitions

| Cell | What is exercised |
|---|---|
| `direct` | Original bytes via `GET /api/v1/items/{id}/stream`; no server transcode process expected |
| `remux` | Stream-copy to fMP4 (`?container=mp4&video_codec=…&audio_codec=…`), including the growing-file first play and the finalized cache hit |
| `hls` | HLS transcode ladder; record the output codec and the encode/decode mechanism actually used |
| `hevc` | An HEVC source. Record the path the decision layer chose and whether the source was 8-bit or 10-bit (10-bit always goes to HLS) |
| `av1` | An AV1 source. Record whether decode was native, hardware, or dav1d, and whether HLS dropped decode hardware |
| `subtitles-text` | A text subtitle track (SRT / ASS / WebVTT) selected during playback; bitmap tracks are out of scope |
| `burn-in` | Server-burned image/video subtitles in the **streaming** path (blocked, ¹) |
| `audio-track-selection` | Switching between alternate audio tracks (blocked, ²) |

## Pass criteria — every cell

A cell can only be marked `pass` when **all six checks pass**. Record each
check explicitly; the helper rejects a pass that omits one or records a
non-pass value.

| Check id | Pass condition | Evidence to capture |
|---|---|---|
| `start_under_5s` | Cold play (no warm remux/HLS cache; note if it was a cache hit) to first frame in **under 5 s** | Screen recording with a visible timer and the server request log timestamps |
| `seek_10s_60s` | Seek backward and forward by **10 s and 60 s** from at least two positions. The player lands at the requested offset and audio/video resume together. Remux: run after the file finalizes or as a cache hit — the documented seek-disabled "~1 min" hint during growth is accepted behavior, not a failure. HLS: MAR-144 currently breaks this (see below) | Screen recording covering all four seeks, or a player log with `currentTime` before/after |
| `pause_resume` | Pause for at least 30 s, then resume at the same position with audio intact | Screen recording; note if audio is missing until a second pause/resume (MAR-144) |
| `no_desync_30min` | 30 minutes of continuous playback with no audio/video drift; note any observed drift | Wall-clock/screen recording and, where available, container timestamps |
| `error_state_honest` | Force one failure in the session (stop the server, request an unprobeable item, or break the network). The client shows a visible, actionable error — never an endless spinner or a silent black frame | Screen recording + client console/network log |
| `no_orphan_ffmpeg` | After close, error, and a seek storm, no Mariner ffmpeg child is left behind | `pgrep -af ffmpeg` before/after plus the server process tree |

Known current violations to account for, not to hide:

- **MAR-144** — HLS seek can lose audio until pause/resume. Any HLS cell's
  `seek_10s_60s` check is expected to fail until it is fixed; record the run
  as `fail` with this note rather than skipping the check.
- **Null-summary spinner** — an item with no probe data leaves the web player
  waiting with no timeout/fallback (known limitation in
  [streaming-validation](streaming-validation.md)). That violates
  `error_state_honest` for the no-probe path; a pass must retest it after the
  grace-period + HLS fallback fix lands.

## Recording a result

Results are append-only JSONL in
[`device-matrix/results.jsonl`](device-matrix/results.jsonl), one object per
line. The shape is in
[`device-matrix/record-template.json`](device-matrix/record-template.json)
(**template only — placeholders, not evidence; never append the template
itself**).

Recorded columns:

| Field | Required | Meaning |
|---|---|---|
| `schema_version` | yes | Always `1` |
| `device` | yes | A device id from the matrix (see helper `--help`) |
| `app_version` | yes | Client/app name + version and OS/device firmware, e.g. `Chrome … (macOS …)` |
| `server_commit` | yes | 7–40 hex Mariner commit for `pass`/`fail`; `n/a` for `blocked`/`not-run` |
| `cell` | yes | A cell id from the matrix |
| `result` | yes | `pass`, `fail`, `blocked`, or `not-run` |
| `checks` | pass/fail | The six checks above; required for `pass`/`fail`, forbidden for `blocked`/`not-run` |
| `blocked_on` | blocked | The dependency, e.g. `C1 adapter not mounted`, `MAR-052` |
| `evidence` | pass/fail | URL or repo-relative path to the recording/log/issue; required for `pass`/`fail` |
| `notes` | fail/blocked/not-run | What was observed; required for `fail`/`blocked`/`not-run` |
| `recorded_at` | yes | UTC ISO-8601 timestamp, filled by the helper |

The helper validates enums, commit format, the check matrix, required
evidence/notes, and single-line fields before appending:

```sh
# A blocked cell (no checks, no evidence; the dependency is the record)
bash scripts/record-device-result.sh \
  --device apple-tv-swiftfin \
  --app "Swiftfin <version> (tvOS <version>)" \
  --server-commit n/a \
  --cell direct \
  --result blocked \
  --blocked-on "C1 adapter not mounted" \
  --notes "no usable Jellyfin endpoint"

# A pass (all six checks required, evidence required) — only after a real run
bash scripts/record-device-result.sh \
  --device chrome-desktop \
  --app "Chrome <version> (<OS>)" \
  --server-commit "<7-40 hex commit>" \
  --cell hls \
  --result pass \
  --evidence "<recording or log URL>" \
  --start pass --seek pass --pause pass \
  --desync pass --error-state pass --no-orphan pass \
  --notes "cold start <n> s; 10 s and 60 s seeks both directions"

# Validate the whole file / render it as Markdown
bash scripts/record-device-result.sh check
bash scripts/record-device-result.sh list
```

`--start`, `--seek`, `--pause`, `--desync`, `--error-state` and
`--no-orphan` accept `pass`, `fail` or `na`. A `fail` needs at least one
`fail` check and notes; a `pass` needs all six to be `pass`. An absent row is
the default `not-run` state — record `not-run` only when a scheduled attempt
was skipped for a stated reason. After a run, update the cell token in the
matrix above to the recorded result (the helper prints the reminder). Never
edit an old row; append a new one for a re-run on a new commit/app version.

## What existing evidence does — and does not — establish

Nothing below is a device-cell pass. These are the only sources that exist
today, and each stops short of a run:

| Existing evidence | What it establishes | What it does not establish |
|---|---|---|
| [streaming capabilities](../streaming-capabilities.md) §3 browser table | `canPlayType`-derived routing expectations per browser/codec | No real playback, start time, seek, pause, 30-minute or process evidence |
| [streaming validation](streaming-validation.md) AV1 forced-VAAPI run | The reference AMD APU has no AV1 decoder entry points; HLS AV1 must fall back to dav1d | No client cell; a capable GPU or another server changes the picture |
| ffmpeg 9.0.1 artifact re-derivation | `ass`/`subtitles` burn-in muxes for **downloads**; subtitle extraction works | Streaming burn-in is not implemented (B¹) |
| MAR-129 "AV1 playback verified on NAS" | The server-side AV1 path was exercised on the NAS | No device/client, and the ticket is a one-line summary, not a reproducible record |
| HLS/remux unit tests (MAR-128, MAR-145) | Code paths and fallback chains behave in unit tests | No hardware decode, device player, or lifecycle evidence |
| MAR-157 references | Edge/Safari matrix verification and the NAS/browser re-verify are *pending*, absorbed into the pre-release gate | Confirms the work is not done, not that it passed |

## Blocked cells and the exact dependency

| Cells | Count | Blocked on | Unblocks when |
|---|---|---|---|
| All `burn-in` cells | 12 | MAR-159 (streaming ASS/subtitle burn-in not shipped; download burn-in only) | Streaming burn-in lands and is playable |
| All `audio-track-selection` cells | 12 | MAR-053 audio half (audio-index serving; one shared HLS audio stream today) | Alternate audio tracks/renditions are served and selectable |
| Apple TV Swiftfin, Apple TV Infuse, Android TV Shield, Android Findroid — direct, remux, HLS, HEVC, AV1, text subs | 24 | C1 (Jellyfin adapter is a library, not mounted; no remux/HLS; discovery and device registration gaps) | `crates/mariner` mounts the adapter, playback transport is served, and a client can log in, browse, and play |
| Chromecast with Google TV — direct, remux, HLS, HEVC, AV1, text subs | 6 | C1 (³) plus MAR-052 (casting/device pairing not shipped) | A supported TV/cast client path exists |

Burn-in and audio-track cells on the five client rows are counted in the first
two rows (12 + 12), so the four rows total the 54 blocked cells.

## Not-run cells

42 cells are unblocked but have no result:

- Desktop Chrome, Edge, Firefox, Safari — 6 cells each (direct, remux, HLS,
  HEVC, AV1, text subtitles).
- Android Chrome — 6 cells.
- Samsung Tizen and LG webOS built-in browsers — 6 cells each.

That is the entire remaining testable surface for 0.1.0. A run on a desktop
browser does not imply anything about a TV browser: Tizen/webOS browser engines
and their MSE/hls.js behavior must be measured, not assumed. Similarly,
Safari's documented direct HEVC support does not imply Edge or Firefox HEVC
support.

Route-specific watch items before spending a run:

- **HLS** — MAR-144 makes the seek check fail predictably; record it as a fail
  with the ticket, not as a pass.
- **HEVC / AV1** — MAR-128's Edge/Safari matrix verification and MAR-145's AV1
  dav1d fallback re-verify are still open; note the path/decode mechanism in
  `notes` so the result is attributable.
- **Remux on Firefox** — MAR-145 explicitly carries the Firefox remux
  engagement re-verify; a Firefox remux pass needs that evidence in the same
  run.
- **Remux seek** — verify the growing-file hint and the post-finalize seek;
  they are two different behaviors and both belong in `notes`.

## Open items that gate this matrix

| Item | State | Cells / checks it gates |
|---|---|---|
| **MAR-128** — HLS codec selection (HEVC/AV1) | Code complete and unit-tested; Edge/Safari browser-matrix verification and doc-cell sync were absorbed into MAR-157 | Edge/Safari `hls`, `hevc`, `av1` cells |
| **MAR-144** — HLS seek loses audio until pause/resume | Open; needs client-side repro + fix | `seek_10s_60s` (and often `pause_resume`) in every `hls` cell |
| **MAR-145** — Streaming NAS re-verify | Three fixes landed and are unit-tested; live NAS/browser re-verification (ac3 5.1 PCE reorder, AV1 dav1d fallback, keyframe-less AV1 trickplay, Firefox remux, remux seek contract, MI Rogue Nation recurrence) absorbed into MAR-157 | Firefox `remux`; AV1 `hls`; `remux` seek checks; audio checks (also blocked by MAR-053) |
| **MAR-157** — Pre-release streaming environment gate | The umbrella gate that owns the actual browser/device/hardware runs; details in [streaming-validation](streaming-validation.md) | Every cell — T10 supplies the format, MAR-157 supplies the runs |
| **C1** — Jellyfin-compatible adapter | Landed as a library; known gaps: binary wiring, remux/HLS transport, discovery endpoints, device registration, logout | All 5 Jellyfin/Android TV rows |
| **MAR-052** — Casting/device pairing | Not shipped | Chromecast row |
| **MAR-053** — Selectable audio tracks | Not shipped (audio half blocked on audio-index serving) | `audio-track-selection` column |
| **MAR-159** — ASS subtitle burn-in in streaming | Not shipped (download burn-in only) | `burn-in` column |
| Null-summary player fallback | Known web-player limitation; no ticket in the current queue | `error_state_honest` for no-probe items |

## Maintenance

- **New device or cell:** add it to `DEVICES` / `CELLS` in
  `scripts/record-device-result.sh` and to the matrix table in this doc; the
  helper rejects ids it does not know.
- **New result:** append through the helper, then update that cell's token.
  Historical rows stay untouched.
- **Weekly/manual check:** `bash scripts/record-device-result.sh check` fails
  on a malformed line; `list` prints the current table.
- **Do not move a cell to `P` from capability docs or a unit test.** A pass
  requires a recorded run with all six checks and an evidence link.
