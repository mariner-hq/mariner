# Streaming Capability Validation

How the claims in
[`streaming-capabilities.md`](../streaming-capabilities.md) were verified, and
the findings that didn't fit the reference itself. Method: the reference's
claims were re-derived against a development database (`media_technical_info`)
and the codebase, plus on-hardware decode tests on the reference deployment.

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
the *next* request. The intended fix is a short grace period followed by an
HLS fallback plus one refetch.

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
