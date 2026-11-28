# Streaming Capabilities — Mariner Playback Reference

Compiled 2026-08-29, **updated 2026-08-30** from the reference deployment used
during development (a mixed movie/TV library of roughly **7,000 items**, ~99%
with ffprobe data), the bundled ffmpeg 9.0.1 artifact, and the Mariner codebase
(stream decision, HLS pipeline, hardware layer, trickplay). Library figures are
**approximate** — they describe a typical self-hosted library, not any
particular deployment. Companion to
[`streaming-validation.md`](features/streaming-validation.md), which records
how these claims were verified.

**Legend:** ✓ verified on the reference deployment · ✓\* hwaccel/encoder exists
in the artifact, driver-dependent, expected to work · ⚠ untested /
hardware-dependent · ✗ not available or not built.

---

## 1. What a typical library looks like (approximate census)

**~7,000 items · >99.9% probed · a handful without probe data** (unprobeable
source files — see the validation doc). The detail columns are
stored and populated: `video_profile`, `video_pix_fmt`, `color_transfer`,
`color_primaries`, `audio_channels`, `audio_sample_rate`.

### Video codecs

| Video codec | Share | Resolution profile |
|---|---|---|
| h264 | ~57% | mostly 720p–1080p, some SD |
| hevc | ~26% | mostly ≥720p |
| av1 | ~8% | mostly ≥1080p |
| mpeg4 (DivX/Xvid) | ~6% | almost all <480p |
| vp9 | ~1% | mostly ≥1080p |

### Bit depth / profiles / HDR

- **pix_fmt:** ~80% 8-bit (`yuv420p`), **~20% 10-bit** (`yuv420p10le`; hevc
  dominates, with small av1 and h264 sets). **Every 10-bit source routes to
  HLS** (web >8-bit gate, §2) — the single biggest "always transcode" bucket in
  a typical library.
- **profiles:** High, Main, **Main 10** (the 10-bit hevc set), mpeg4's
  Advanced Simple Profile, vp9 Profile 0, plus small Constrained Baseline /
  Simple / High 10 sets.
- **HDR: a handful of items (~0.1%)** — `color_transfer=smpte2084` +
  `bt2020` primaries, hevc (10-bit mostly). HDR content is negligible →
  tonemapping stays deferred (Gap 5).

### Containers (by file extension)

| Ext | Share | Content |
|---|---|---|
| mp4 | ~46% | h264 · av1 · some hevc |
| mkv | ~43% | hevc · h264 · some vp9/av1/mpeg4 |
| avi | ~6% | mpeg4 |
| flv | ~2% | h264 |
| webm | ~1.5% | av1 · vp9 |
| m4v | ~1% | hevc |

### Audio

**Primary track:** aac (~80%) dominates; mp3, ac3, opus and eac3 in
single-digit shares; dts/truehd/vorbis rare (<0.5%); ~0.1% no audio. **All
tracks:** the same codecs; 6-channel tracks are common on ≥1080p content;
sample rates are almost all 48 kHz, with some 44.1 kHz.

### Subtitles

SRT (`subrip`) and `mov_text` dominate; **image subtitles (PGS/VobSub) sit on a
significant share of items** — these are listed by Mariner but are **not
servable as WebVTT** (ffmpeg cannot convert bitmap subtitles to text), so they
are shown disabled in the player. Text-subtitle extraction + WebVTT conversion
covers SRT/ASS/SSA/VTT.
`ass` is rare.

### Durations

Typical self-hosted mix: TV episodes (10–45 min) and movies (45–90+ min),
with a long tail of shorter clips.

---

## 2. How playback works (the decision layer)

1. **>8-bit gate:** any source whose `video_pix_fmt` is 10/12-bit
   (`*10le/12le`, `p010/p012`, …) skips direct and remux entirely and goes
   **straight to HLS** (`isHighBitDepth` in `direct-play.ts`) — native
   high-bit-depth decode renders BLACK video in Chromium (observed on a 10-bit
   AV1 test file), while the HLS transcode always outputs 8-bit.
2. The **web player probes the browser** — `canPlayType` with RFC 6381 codec
   hints (`web/src/features/player/lib/direct-play.ts`):
   `video/mp4; codecs="avc1.64001F, mp4a.40.2"` etc., container map
   mp4/m4v/mov → `video/mp4`, webm → `video/webm`, mkv → `video/x-matroska`,
   avi/ts/mpg also mapped.
3. **Direct play by default:** when the browser reports it can play the
   source's container+codecs, the player streams the **original file** via
   `GET /api/v1/items/{id}/stream` (HTTP Range, RFC 7233: 200/206/416) —
   **zero transcode, zero CPU** (`crates/api/src/routes/media/stream.rs`). No probe
   data → direct play is the safe default
   (`TranscodeService::can_direct_play`, `crates/core/src/services/media/transcode.rs`:
   exact case-insensitive match on container token + video + audio codec).
4. **Remux (Direct Stream):** when the browser can't play the **container**
   but the codecs are fMP4-remuxable, the player probes `video/mp4; codecs=…`
   and requests `/stream?container=mp4&video_codec=…&audio_codec=…`. The
   server's `can_remux` (beside `can_direct_play`) stream-copies the source
   into a cached fragmented MP4 (`-c copy`, `[remux]` cache_dir, keyed by
   item+mtime+size+anchor) — **no re-encode, ≈0 CPU**. **Exact remux whitelist
   (from `transcode.rs`):** source container is matroska/webm/avi/mov/flv
   (never mp4/mov — those direct-play) AND
   `(h264 + aac|mp3) | (hevc + aac) | ((av1|vp9) + opus) | video-only`, source
   codec == target codec. **v2 stream-then-finalize:** a first play starts in
   ~1–2 s from the **growing** file (chunked 200, `Accept-Ranges: none`), seek
   disabled with a "~1 min" hint; the background job finishes in ~1–1.5 min and
   the same URL flips to full Range + real Content-Length (a `.done` marker is
   the flip) — the player polls HEAD and re-points `src` at the finalized
   file. `start_seconds` anchors the remux at a resume/far-seek target; a
   far-seek during growth re-anchors; closing mid-growth keeps the job for a
   rewatch cache-hit (hybrid, TTL-bounded). Later plays are instant cache hits.
5. **HLS transcode only when incompatible:** the player mints an HLS session
   (`/api/v1/items/{id}/hls`) — universal transcode to the fixed
   **H.264 + AAC 128k** ladder (`hardware.rs`: libx264 / h264_vaapi /
   h264_nvenc / h264_qsv), decode via the configured mechanism's `-hwaccel`
   (vaapi / cuda / qsv / software). **AV1 session behavior:** when the device
   can't hw-decode AV1, the fallback chain drops decode hwaccel — **dav1d
   decodes, the hardware H.264 encoder still encodes** (~2 cores, ~4–5 s
   start) instead of limping to pure software libx264. Capable GPUs keep the
   GPU ladder.
6. Direct-play errors fall back to HLS on retry; no user choice anywhere — one
   play path.

**Consequence:** the "streaming options" story is *direct play where the
browser can play the source, remux where the codecs fit the whitelist,
transcode everywhere else — including every 10-bit item*.

---

## 3. Coverage (a typical library, classified against the actual rules)

| Coverage | Approx. share | Buckets |
|---|---|---|
| **direct** | **~48%** | 8-bit mp4/m4v (h264+aac · h264+ac3/eac3 · av1+aac · hevc+aac) · webm av1/vp9+opus |
| **remux** | **~22%** | mkv h264+aac/mp3 · mkv hevc+aac 8-bit · mkv vp9+opus · flv h264+aac |
| **HLS — 10-bit gate** | **~20%** | hevc/av1/h264 10-bit (any container) |
| **HLS — mpeg4** | **~6%** | avi · mkv (SW decode, not remuxable) |
| **HLS — codec pair** | **~2.5%** | mkv hevc/h264 + ac3/eac3/opus 8-bit (audio not in the remux whitelist) |
| **HLS — dts/vorbis** | <0.5% | mkv + dts/truehd/vorbis |
| **unknown (no probe)** | ~0.1% | 5 broken/unprobeable files in the reference library — direct-play fallback server-side; the web player waits on the probe (see validation doc) |

Per-bucket detail (typical desktop browser):

| Source | Chrome/Edge | Firefox | Safari | Mariner behavior |
|---|---|---|---|---|
| mp4/m4v · h264 · aac | ✓ | ✓ | ✓ | **direct play, 0 CPU** |
| mp4/m4v · h264 · ac3/eac3 | ✓ | ✗ → HLS | ✓ | direct on Chrome/Edge/Safari |
| mp4 · av1 · aac | ✓ | ✓ | ⚠ | direct on modern browsers |
| mp4/m4v · hevc (8-bit) | ⚠ HEVC MSE (OS-dep.) | ✗ | ✓ | direct or HLS per browser |
| **hevc/av1/h264 10-bit (any container)** | — | — | — | **HLS always** (>8-bit gate) |
| webm · av1/vp9 + opus | ✓ | ✓ | ✓ | **direct play** |
| mkv · **h264** + aac/mp3 | ✗ | ✗ | ✗ | **remux → mp4, 0 CPU** |
| mkv · hevc + aac (8-bit) | ✗ | ✗ | ✗ | remux where the browser plays hvc1 |
| mkv · vp9 + opus | ✗ | ✗ | ✗ | **remux → mp4** |
| **flv · h264 + aac** | ✗ | ✗ | ✗ | **remux → mp4** (flv is remuxable) |
| mkv · hevc/h264 + ac3/eac3/opus (8-bit) | ✗ | ✗ | ✗ | HLS transcode (audio not remuxable; ac3/eac3 passthrough makes it cheap) |
| avi · mpeg4 | ✗ | ✗ | ✗ | HLS transcode (SW decode) |
| mkv · h264/hevc + dts / truehd | ✗ | ✗ | ✗ | HLS transcode (audio → AAC) |

**Net:** **~48% direct (0 CPU)** + **~22% remux (≈0 CPU)** = **~70% of a
typical library streams with no encode**; the remaining ~30% transcodes, and
**two-thirds of that is the 10-bit gate** (codec-independent — an 8-bit
re-encode of the same files would direct-play).

---

## 4. Hardware decode × codec matrix (what the 9.0.1 artifact can do)

| Codec | SW decode | VAAPI (AMD reference) | CUDA/NVDEC (NVIDIA) | QSV (Intel) |
|---|---|---|---|---|
| h264 | ✓ | ✓\* (universal) | ✓ (`nvdec_h264`) | ✓ |
| hevc | ✓ | ✓ **verified** (Main 10) | ✓ (`nvdec_hevc`) | ✓ |
| av1 | ✓ (native + dav1d) | **✗ on an AMD APU without an AV1 decoder block** — 8-bit plays direct; 10-bit is SW dav1d | ✓ (`nvdec_av1`, Turing+) | ⚠ (`av1_qsv`) |
| vp9 | ✓ | ✓\* (`vaapi_vp9.c`) | ✓ (`nvdec_vp9`) | ✓ |
| mpeg4 | ✓ | ✗ (hwaccel exists, no modern driver support) | ✗ (legacy GPUs only) | ✗ |
| mpeg2/vc1/wmv3/vp8 | ✓ | ✓\* | ✓\* | ✓\* |

**AV1 (verified on the reference deployment):** the reference APU has **no AV1
decoder block** → **all AV1 decode is software dav1d**. 8-bit AV1
direct-plays/remuxes with zero server cost (browsers play AV1 natively).
**10-bit AV1 is refused by the vaapi decoder** ("No support for codec av1
profile 0") even though the boot probe (a clean 10-bit synthetic clip)
*surface-decodes* → the probe result is honest for the **clip** but cannot gate
real files → the HLS fallback chain drops decode hwaccel for AV1 (§2, item 5).

Verified against ffmpeg 9.0.1 source: VAAPI hwaccels for av1/hevc/vp9/h264
(`vaapi_*.c`); NVDEC hwaccels for av1/h264/hevc/vp9/vp8/vc1/wmv3/mpeg1/2/4
(`nvdec_*.c`); **no separate `hevc_vaapi`/`h264_vaapi` decoders** — hardware
decode attaches to the native decoders via hwaccel tables, which is why
`hwdecode=true` must be verified by the debug marker, not the stream mapping.

**Encoders in the artifact (ffmpeg 9.0.1, 2026-11-28):** `h264_vaapi` ·
`h264_nvenc` · `h264_qsv` · `libx264` · `hevc_vaapi` · `hevc_nvenc` ·
`hevc_qsv` · `libx265` · `av1_nvenc` · `av1_vaapi` · `libaom-av1` ·
`h264_v4l2m2m` (compiled; functional only with a V4L2-M2M device) · the
`ass`/`subtitles` filters (libass + DejaVu fonts). Mariner wires
H.264/HEVC/AV1 for HLS and downloads; VP8/VP9 remain unwired (their software
`libvpx` encoder is not built, so a VP8/VP9 stream request is rejected with
a 422 instead of a spawn failure). **Not built:** VideoToolbox (macOS),
Vulkan, software libvpx (VP8/VP9 encode), AMF, MediaCodec — the Linux
artifact surface is **VAAPI + NVIDIA (NVENC/NVDEC/CUVID) + QSV + V4L2-M2M +
software**.

**NVENC driver floor:** the artifact is built against NVENC API **12.1**, so
the host Linux driver must be **≥ 530.41.03**. A lower driver disables every
NVENC codec (not just AV1); Mariner's boot probe fails closed to software.

---

## 5. Streaming options — what Mariner does today

| Option | Status | Detail |
|---|---|---|
| Direct play (original file, Range) | ✓ implemented, **default** | Player `canPlayType` probe → `/stream` 200/206/416; 0 CPU; no-probe items direct-play by default server-side |
| **Direct Stream (mkv→fMP4 remux, `-c copy`)** | ✓ implemented | `can_remux` tier between direct and transcode; exact whitelist (§2, item 4); **v2 stream-then-finalize**: growing file streams immediately, flips to Range serving when the `.done` marker appears; anchored (`start_seconds`); ≈0 CPU; `[remux]` config (cache_dir/max_concurrent/ttl) |
| **>8-bit → HLS gate** | ✓ implemented | `isHighBitDepth` in the player sends every 10/12-bit source straight to HLS — native high-bit-depth decode is unreliable (black video in Chromium); HLS always outputs 8-bit |
| HLS adaptive transcode | ✓ implemented | Fixed 1080p/720p/480p ladder (+SD passthrough tier) |
| **AV1 HLS fallback chain** | ✓ implemented | When hw AV1 decode is unavailable, sessions decode via **dav1d + h264_vaapi** (keep the HW encoder) instead of limping to pure software libx264; capable GPUs keep the GPU ladder |
| Video output codec | H.264 default; **HEVC/AV1 selectable** | `hls.output_video_codec`: `h264` (default) / `hevc` / `av1`; HEVC/AV1 are hardware-only, per-codec-probed at startup, fail closed to H.264 (an AMD APU without an AV1 encoder block: HEVC yes, AV1 no); `LadderEncoder` = codec×mechanism |
| Audio output | AAC 128k re-encode by default; **ac3/eac3 passthrough**; **6ch PCE fix** | ac3/eac3 sources `-c:a copy`-ed into every variant (5.1 preserved) when `hls.audio_passthrough_codecs` is set; **6-channel re-encodes get `aformat=channel_layouts=5.1`** (SL/SR→BL/BR reorder — native AAC emits a PCE for `5.1(side)` that hls.js can't parse); **>6ch sources (7.1.4 etc.) downmix to 5.1** in the re-encode (`-ac 6`), passthrough is never capped; dts/truehd stay AAC |
| HW decode | VAAPI · CUDA (NVIDIA) · QSV (Intel) | HEVC-Main10 VAAPI verified; AV1 SW on the reference APU |
| HW encode | VAAPI / NVENC / QSV | Verified working; CPU cost = scale/download round-trip |
| SW fallback | ✓ | libx264 + native decoders; silent per-session fallback |
| **Trickplay generation** | ✓ adaptive | `-skip_frame nokey` fast path for every codec incl. AV1; on an **empty sprite** (keyframe-less streams — some remux tools produce zero-keyframe files) retries once with a full decode. CPU bounded by `trickplay.max_concurrent` × `ffmpeg_threads` (auto = cores÷jobs, cap 4/job) |
| Subtitles | ✓ | Text tracks (SRT/ASS/VTT): discovery, one-pass WebVTT extraction, background pre-extraction, and on-demand provider download. Bitmap (PGS/VobSub) tracks are listed but not servable. Player renders a custom WebVTT overlay |

---

## 6. Gaps — what's missing, and build effort (ranked)

| # | Gap | Effort | Build detail |
|---|---|---|---|
| 1 | ~~mkv → fMP4 remux direct-play~~ ✅ **shipped** | — | `can_remux` tier + cached `-c copy` fMP4; **v2** streams the growing file on first play (chunked, seek disabled + "~1 min" hint) and flips the same URL to Range serving on completion (player polls HEAD); `start_seconds` anchors resumes/far-seeks, re-anchors cancel the old job, close keeps the job for a rewatch cache-hit. **Deferred:** webm output target for av1/vp9. |
| 2 | ~~Store profile/pix_fmt/HDR/channels in `media_technical_info`~~ ✅ **shipped** | — | `video_profile`/`video_pix_fmt`/`color_transfer`/`color_primaries`/`audio_channels`/`audio_sample_rate` columns exist and are populated — the >8-bit gate relies on them. |
| 3 | **Audio passthrough in HLS (ac3/eac3)** | **Medium (~3–5 d)** | `-c:a copy` per variant for a whitelist (ac3, eac3 — TS/hls.js-compatible in Chrome/Edge); **shipped**; dts/truehd stay AAC (no browser MSE support); config `hls.audio_passthrough_codecs`. |
| 4 | ~~Output codec selection (HEVC/AV1)~~ ✅ **shipped** | — | `LadderEncoder` codec×mechanism matrix (NVENC/VAAPI h264/hevc/av1; QSV & VideoToolbox h264/hevc; V4L2M2M h264); config `hls.output_video_codec`; per-codec startup probe, fail-closed to the H.264 ladder. |
| 5 | **HDR tonemapping** | **Large (~2 wks, incl. artifact rebuild)** | **A typical library has only a handful of HDR10 items (~0.1%)** → **deferred indefinitely** unless HDR content grows. Detection works (Gap 2); the ladder would need `zscale`/`libplacebo` or `tonemap_vaapi`. |
| 6 | ~~AV1 decode without a decoder block~~ ✅ **verified** | — | **Verdict: software dav1d.** 8-bit AV1 = zero server cost (direct/remux). 10-bit AV1 = dav1d + h264_vaapi in HLS; trickplay = adaptive keyframe-skip (the `-skip_frame nokey` zero-frames case was a **keyframe-less file defect**, not an artifact bug — clean AV1 files return their keyframes on every build). |

---

## 7. Verification commands (run against your own deployment)

```sh
# AV1: a FORCED -hwaccel vaapi decode hard-fails (ENOSYS, frame=0) on devices
# without an AV1 decoder block — a 0 "Decode to surface" count means "VAAPI AV1
# refused", NOT "dav1d software". Verify the dav1d path WITHOUT hwaccel:
docker exec mariner ffmpeg -hide_banner -loglevel info -t 10 \
  -i "/path/to/<an_av1_file>.mkv" -f null - 2>&1 | grep -E "frame=|Error"

# The definitive library census (no codecs unknown to Mariner's decision layer)
sqlite3 mariner.db "SELECT video_codec, audio_codec, container, video_pix_fmt, \
  audio_channels, count(*) FROM media_technical_info GROUP BY 1,2,3,4,5 ORDER BY 6 DESC;"

# Items WITHOUT probe data (the only true "unknown" class — see the validation doc)
sqlite3 mariner.db "SELECT count(*) FROM media_items i LEFT JOIN media_technical_info t \
  ON t.media_item_id=i.id WHERE t.id IS NULL;"

# HDR content check
docker exec mariner ffprobe -v error -select_streams v:0 \
  -show_entries stream=codec_name,color_transfer,color_primaries \
  -of default=noprint_wrappers=1 "/path/to/file.mkv"
```

---

## 8. Appendix — kind families (approximate, typical library)

Unique kind = `ext × video_codec × audio_codec × pix_fmt × channels`. The
decision layer covers **all of them** — direct, remux, or HLS; there is no
probed file kind that falls through with no playback path.

| Kind family | Approx. share | Coverage |
|---|---|---|
| mp4/m4v · h264 · aac (8-bit) | ~35% | direct |
| mp4 · av1 · aac (8-bit) | ~7% | direct |
| mp4/m4v · hevc · aac (8-bit) | ~2% | direct (Safari) or HLS |
| mp4 · h264 · ac3/eac3 (8-bit) | ~3% | direct on Chrome/Edge/Safari, HLS on Firefox |
| mkv · h264 · aac/mp3 (8-bit) | ~16% | remux |
| mkv · hevc · aac (8-bit) | ~4% | remux |
| mkv · vp9 · opus (8-bit) | ~1% | remux |
| flv · h264 · aac | ~2% | remux |
| any container · 10-bit hevc/av1/h264 | ~20% | HLS (10-bit gate) |
| avi/mkv · mpeg4 | ~6% | HLS (SW decode) |
| mkv · hevc/h264 + ac3/eac3/opus (8-bit) | ~2.5% | HLS (codec pair) |
| mkv · h264/hevc + dts/truehd/vorbis | <0.5% | HLS |
| no probe data | ~0.1% | unknown — broken/unprobeable files (see validation doc) |

---

## 9. Validation re-check — 2026-08-30

**Moved:** the full findings now live in
[`streaming-validation.md`](features/streaming-validation.md) — the AV1
forced-VAAPI result, the no-probe items decomposed (never-probed vs broken
source files), census corrections, container-vs-extension mismatches, and open
next steps. In-place corrections were applied to §1 (HDR, profiles, audio),
§3 (unknown row), §7 (AV1 command), §8 (kind counts).

---

## 10. Formats outside a typical library (untested paths)

Formats with zero representation in the reference library — every one of
these paths is **untested end-to-end**:

| Format family | What Mariner would do today |
|---|---|
| **m2ts/mts (Blu-ray)** | Not in any container map → HLS transcode (SW/HW decode + encode). Heaviest untested path: 4K HEVC10 + DTS-HD. `content_type_for` has no mpegts/ts arm → would serve `octet-stream` if ever direct-requested |
| **mov** | Would direct-play (map mov→video/mp4, container token matches) — untested, incl. ProRes/DNxHD variants |
| **wmv/asf (vc1/wmv3)** | HLS SW decode only (matrix row ✓\*, never exercised) |
| **mpg/vob (MPEG-PS, mpeg2)** | HLS SW decode; mpg maps to `video/mpeg` in the client probe (harmless) |
| **ogv/ogm (Theora) · rmvb (RealVideo) · old flv1/h263** | HLS SW decode |
| **vp8-in-webm** | Would direct-play (webm map) — untested |
| **audio-only (mp3/flac/wav/m4a) + music libraries** | **The structural gap:** `can_remux` hard-requires video, the container map has no wav/mp3/ogg, and the transcode path expects a video stream — a `music`-type library (schema-supported) has never exercised the decision layer |
| **mka/mks (audio/sub-only matroska)** | Same audio-only hole |
| **8-bit 4:2:2/4:4:4 h264 (Hi422P/Hi444PP)** | Not gated (8-bit); the `avc1.64001F` probe fails → HLS |
| **HLG HDR (`arib-std-b67`)** | Not flagged by the smpte2084 HDR census; 10-bit HLG gated by bit depth, 8-bit HLG would direct-play (likely washed out) |
| **Dolby Vision (dvhe, 10-bit)** | Caught by the >8-bit gate (mostly) → HLS |
| **p012 / 12-bit** | Gate regex already covers `p01[026]`/`*12le` — future-proof, untested |
| **flac/alac/pcm inside mkv/mp4** | Not in any remux pair → HLS (AAC re-encode) |
