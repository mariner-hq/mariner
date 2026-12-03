# Streaming Capability Validation

How the claims in
[`streaming-capabilities.md`](../streaming-capabilities.md) were verified, and
the findings that didn't fit the reference itself. Method: the reference's
claims were re-derived against a development database (`media_technical_info`)
and the codebase, plus on-hardware decode tests on the reference deployment.

## Real-device matrix (T10)

The per-device coverage plan, pass criteria and recording format live in
[`device-matrix.md`](device-matrix.md). It is deliberately empty of results:
as of 2026-11-29 no device cell has a recorded `pass` or `fail`, so the
claims above remain server-side / code-derived, not client-verified. Use
`scripts/record-device-result.sh` to append a run; the matrix names the cells
blocked on MAR-052, MAR-053 and MAR-159 and the cells gated by
MAR-128/144/145/157.

## What checked out

Every headline claim in the reference re-derives exactly: the codec /
pix-fmt / profile / audio / subtitle census, the direct / remux / HLS coverage
split, and the decision-layer rules (container-token matching, the exact remux
whitelist, the >8-bit gate, the browser-probe order). Minor count corrections
were applied in place during the re-check — e.g. one HDR item is 8-bit despite
its PQ transfer tag, and an audio-track total was off by one track with NULL
channels.

Formats with zero in-library representation — m2ts/mts, mov, wmv/asf, mpg/vob,
Theora/RealVideo, audio-only (music libraries), 4:2:2/4:4:4 h264, HLG, Dolby
Vision, 12-bit, flac/alac/pcm — are catalogued in the reference's §10. None of
those paths has been exercised end-to-end.

## AV1 decode — reference deployment (AMD VAAPI)

A forced `-hwaccel vaapi` decode of a real AV1 file **hard-fails** on the
reference APU: `Error submitting packet to decoder: Function not implemented`
(ENOSYS, repeated), `frame=0` — the driver exposes **no AV1 decoder entry
points**. Two consequences:

- A `grep -c "Decode to surface"` check is **not a software-decode check**:
  `0` means "VAAPI AV1 refused" (that run decoded 0 frames), not "decoded in
  software". Verify dav1d without hwaccel, or from an HLS session log:

  ```sh
  docker exec mariner ffmpeg -hide_banner -loglevel info -t 10 \
    -i "/path/to/<an_av1_file>.mkv" -f null - 2>&1 | grep -E "frame=|Error"
  ```

- This confirms the HLS fallback-chain design: sessions drop decode hwaccel
  for AV1 and use dav1d for decode + the hardware H.264 encoder; a session
  that kept the vaapi decode would fail exactly like the forced run. 8-bit
  AV1 direct play / remux is unaffected — browsers decode AV1 natively, so
  the server never touches the GPU.

## Items without probe data

A small share of a typical library has no stored probe data — in the reference
library the probe pass completed (2026-08-30) and left **5 items**, all
unprobeable. Two causes, in general:

- **Never probed:** an interrupted scan/probe pass leaves a library's probe
  phase unfinished. These are probeable — one probe pass populates them and
  lets the >8-bit gate see any 10-bit files among them (an unprobed 10-bit
  file cannot be gated, which is the black-video risk the gate exists to
  prevent). The reference library's missing probe data is now populated (73
  items, incl. **10 previously-unprobed 10-bit HEVC files now correctly
  gated** to HLS).
- **Broken source files:** a few items fail ffprobe outright (0-byte or
  truncated files — `moov atom not found`, `Invalid data found`). No probe,
  remux, or player change can play a 0-byte file; replace or delete the file
  on disk (`find <media-root> -size 0`). The remaining 5 reference-library
  items are four 0-byte/truncated TV files and one ~1 GB mp4 with a **missing
  `moov` atom** (an interrupted download that wrote `mdat` but never
  finalized the index — unplayable by any player, not a Mariner gap).

**Web player behavior (known limitation):** the server's
`can_direct_play(None)=true` fallback is unreachable from the web UI — a null
technical summary leaves the player's playback mode undecided ("probe still
running") with no refetch or timeout, showing a spinner instead of falling
back. The on-demand probe enqueued by the technical-info endpoint only helps
the *next* request. Fix tracked as MAR-178: persist the probe outcome on the
item and expose it on technical-info, so a failed probe decides immediately
and a pending one waits briefly — no client-side guess.

## Container-vs-extension mismatches

Extension and probed container can disagree on a small number of files
(mislabeled extensions). The decision layer keys on the **probed container**,
so behavior stays correct in every observed case — e.g. mkv-extension files
that probe as FLV still remux (flv is remuxable), and the one mp4-extension
file that probes as MPEG-TS transcodes instead of direct-playing (mpegts is
neither a direct-play container token nor remuxable). Extension-based census
tables cannot see these; probe-based classification can.

## Open next steps

- **Probe pass for never-probed items** ✅ done (2026-08-30): 73 items
  populated, incl. 10 previously-unprobed 10-bit HEVC files now gated; the
  reference library's unknowns dropped to 5 (all unprobeable).
- **Remux-whitelist extension to ac3/eac3** (~90 items in a typical library →
  zero-CPU remux) and the **player fallback for null-summary items** (HLS
  after a short grace + one refetch) remain the candidate improvements.
- **Real-device coverage** is now recordable: see the
  [device & client matrix](device-matrix.md) and its
  `scripts/record-device-result.sh` helper. No cell has been run yet; the
  matrix marks the blocked dependencies and the open MAR-128/144/145/157
  items.

## ffmpeg 9.0.1 artifact uplift (2026-11-28)

The `mariner-ffmpeg` artifact was rebuilt and re-published as `:9.0.1`
(dynamically linked). Re-derived against the new binary and the app runtime:

- **New in the artifact:** `ass`/`subtitles` filters (libass + fonts),
  `libaom-av1` (software AV1), `h264_qsv`/`hevc_qsv` (oneVPL), and
  `h264_v4l2m2m` (was already compiled). Still **not built:** Vulkan,
  software libvpx (VP8/VP9), VideoToolbox.
- **NVENC floor moved from 13.1 to 12.1.** The previous artifact required
  driver 610; the new one requires 530.41.03. Verified on RTX 5090 with
  driver 595.99.02: the real `h264_nvenc` init probe exits 0. The old
  artifact failed on the same host with `Driver does not support the
  required nvenc API version. Required: 13.1 Found: 13.0`.
- **AV1 VAAPI encode is still GPU/driver-dependent.** The reference APU
  reports `No usable encoding entrypoint found for profile
  VAProfileAV1Profile0`; the per-codec probe correctly drops AV1 while
  keeping H.264/HEVC. This is hardware, not the artifact.
- **The AV1 hardware-decode probe can now run.** `probe_codec_decode` builds
  its test clip with `libaom-av1`, which the old artifact lacked; capable
  VAAPI GPUs are now measured instead of always falling back.
- **Subtitle burn-in verified end-to-end:** `subtitles=<path>` muxes with the
  new artifact (libass + DejaVu), so the download burn-in path is live. The
  app image must ship `libass9`, `libaom3`, `fontconfig`, and
  `fonts-dejavu-core` (it does).

- **QSV is installed-but-unverified.** The artifact ships
  `h264_qsv`/`hevc_qsv` and the image installs the iHD + oneVPL runtime
  (`intel-media-va-driver`, `libmfx-gen1.2`, `libvpl2`), but the QSV branch was
  **not runtime-verified** on the reference deployment (no Intel GPU).
