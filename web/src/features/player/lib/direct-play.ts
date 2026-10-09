import type { components } from "@/types/api";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

/** How an item plays — decided under the hood from the browser's support.
 *  `direct` = the source file itself, `remux` = Direct Stream (the server
 *  stream-copies the source into an mp4 the browser plays — no re-encode),
 *  `hls` = adaptive transcode. `null` = not decided yet (probe pending). */
export type PlaybackMode = "direct" | "remux" | "hls" | null;

/** Container → MIME base for the browser's `canPlayType` probe. ffprobe
 *  reports `format.format_name` (comma-joined aliases), so each part is
 *  checked. */
const CONTAINER_MIME: Record<string, string> = {
  mp4: "video/mp4",
  m4v: "video/mp4",
  mov: "video/mp4",
  webm: "video/webm",
  mkv: "video/x-matroska",
  matroska: "video/x-matroska",
  ts: "video/mp2t",
  mpegts: "video/mp2t",
  avi: "video/x-msvideo",
  mpg: "video/mpeg",
  mpeg: "video/mpeg",
};

/** Bare container MIME for the probed source, or null when the container
 *  isn't one the browser <video> element understands. Codecs are appended by
 *  the caller — never bake them in here or the probe string would carry two
 *  `codecs=` parameters, which strict media-type parsing rejects. */
export function directPlayMime(summary: TechnicalSummary | null): string | null {
  if (!summary?.container) return null;
  return (
    summary.container
      .split(",")
      .map((part) => CONTAINER_MIME[part.trim()])
      .find(Boolean) ?? null
  );
}

/** RFC 6381 codec hints for `canPlayType` probes. Engines reject simple
 *  names like `"h264"` in the codecs parameter even when they can play the
 *  stream, so map the probed codec names to canonical tags before probing. */
const CODEC_HINTS: Record<string, string> = {
  h264: "avc1.64001F",
  hevc: "hvc1.1.6.L93.B0",
  vp9: "vp09.00.10.08",
  av1: "av01.0.04M.08",
  aac: "mp4a.40.2",
  mp3: "mp4a.40.34",
  opus: "opus",
  vorbis: "vorbis",
  flac: "flac",
};

/** Build the `canPlayType` probe strings for a MIME + codec list: RFC 6381
 *  hints first, raw names as a last resort for codecs without a mapping. */
function probesFor(mime: string, codecs: string[]): string[] {
  if (codecs.length > 0) {
    return [
      `${mime}; codecs="${codecs.map((c) => CODEC_HINTS[c.toLowerCase()] ?? c).join(", ")}"`,
      `${mime}; codecs="${codecs.join(", ")}"`,
    ];
  }
  return [mime];
}

/** Whether any probe is accepted by the engine — a thrown `canPlayType`
 *  (exotic codecs string) means "can't play", never a crash. */
function acceptsAny(video: HTMLVideoElement, probes: string[]): boolean {
  try {
    return probes.some((probe) => video.canPlayType(probe) !== "");
  } catch {
    return false;
  }
}

/** Whether the browser can play the source file directly (no transcode). The
 *  decision is made under the hood — users never choose direct vs HLS. */
export function canDirectPlay(video: HTMLVideoElement | null, summary: TechnicalSummary | null): boolean {
  const mime = directPlayMime(summary);
  if (!video || !mime) return false;
  const codecs = [summary?.video_codec, summary?.audio_codec].filter(Boolean) as string[];
  return acceptsAny(video, probesFor(mime, codecs));
}

/** Codec pairs the server's remux path (`-c copy` → fMP4) can carry. Must
 *  mirror `TranscodeService::remuxable_pair` in crates/core — a drift here
 *  would have the player request a remux the server refuses (which then
 *  transcodes, a graceful but wasteful fallback). */
const REMUXABLE_PAIRS: Record<string, string[]> = {
  h264: ["aac", "mp3"],
  hevc: ["aac"],
  av1: ["opus"],
  vp9: ["opus"],
};

/** Source containers the server's remux path accepts — mirrors
 *  `REMUXABLE_SOURCE_CONTAINERS` in crates/core (services/transcode.rs).
 *  Sources whose container includes mp4/mov are rejected server-side (they're
 *  browser-direct-playable — the direct-play decision owns them); the client
 *  must mirror that, or it picks "remux" for a server that answers with a
 *  transcode fallback (M3). */
const REMUXABLE_CONTAINERS = ["matroska", "webm", "avi", "flv"];

/** Whether the source codecs+container are a pair the server can stream-copy
 *  into a browser-playable mp4. Mirrors
 *  `TranscodeService::can_remux`: the container guard (mp4/mov sources are
 *  direct-play's job) AND the codec-pair check (video-only sources included,
 *  matching the server's `remuxable_pair`). */
export function remuxableCodecs(summary: TechnicalSummary | null): boolean {
  if (!summary) return false;
  const containerTokens = (summary.container ?? "")
    .split(",")
    .map((t) => t.trim().toLowerCase());
  if (containerTokens.some((t) => t === "mp4" || t === "mov")) return false;
  if (!containerTokens.some((t) => REMUXABLE_CONTAINERS.includes(t))) return false;
  const video = summary.video_codec?.toLowerCase();
  const audio = summary.audio_codec?.toLowerCase();
  if (!video) return false;
  if (audio) return (REMUXABLE_PAIRS[video] ?? []).includes(audio);
  return true; // video-only source
}

/** The remux stream URL: the server's `can_remux` re-validates the codecs
 *  against the probe data and serves the cached fMP4 through Range (falling
 *  back to a transcode only when the request is genuinely impossible).
 *  `startSeconds` anchors the remux at a playhead (WI-5 v2) — the job
 *  fast-seeks there, so a resume/far-seek starts instantly instead of
 *  blocking for the file to catch up. */
export function remuxStreamUrl(
  itemId: string,
  summary: TechnicalSummary | null,
  startSeconds = 0,
): string {
  const params = new URLSearchParams({ container: "mp4" });
  if (summary?.video_codec) params.set("video_codec", summary.video_codec);
  if (summary?.audio_codec) params.set("audio_codec", summary.audio_codec);
  if (startSeconds > 0) params.set("start_seconds", String(startSeconds));
  return `/api/v1/items/${itemId}/stream?${params.toString()}`;
}

/** Whether the browser can play the remux target (`video/mp4` with the
 *  source's codecs) — e.g. an engine that rejects `hvc1` still goes to HLS. */
export function canRemuxPlay(video: HTMLVideoElement | null, summary: TechnicalSummary | null): boolean {
  if (!video || !remuxableCodecs(summary)) return false;
  const codecs = [summary?.video_codec, summary?.audio_codec].filter(Boolean) as string[];
  return acceptsAny(video, probesFor("video/mp4", codecs));
}

/** Whether the probed source has >8-bit video. Native high-bit-depth decode
 *  is unreliable across engines — 10-bit AV1 renders BLACK video with working
 *  audio in Chromium (Doctor Strange, NAS test drive 2026-08-30), while the
 *  HLS transcode always outputs 8-bit H.264. Such sources skip direct/remux
 *  and go to HLS — the transcode path is the only one that always works. */
function isHighBitDepth(summary: TechnicalSummary | null): boolean {
  const fmt = summary?.video_pix_fmt?.toLowerCase() ?? "";
  // ffmpeg 10/12-bit formats: `*10le`/`*12le` suffixes, `p010`/`p012`
  // (VAAPI NV12-family), `yuv420p10`/`yuv422p10`/`yuv444p10` families.
  // 8-bit formats (`nv12`, `yuv420p`, `yuvj420p`, …) match nothing here.
  return /(10le|12le|10be|12be|p01[026]|yuv420p1[02]|yuv422p1[02]|yuv444p1[02])/.test(fmt);
}

/** Whether the source's container is one the player understands — either
 *  natively playable (`CONTAINER_MIME`) or remuxable (`REMUXABLE_CONTAINERS`).
 *  Distinguishes a genuine container gap from a codec gap in the HLS reason. */
function hasKnownContainer(summary: TechnicalSummary | null): boolean {
  if (directPlayMime(summary)) return true;
  const tokens = (summary?.container ?? "").split(",").map((token) => token.trim().toLowerCase());
  return tokens.some((token) => REMUXABLE_CONTAINERS.includes(token));
}

/** Why an item plays the way it does — the per-item transparency layer.
 *  Client-derived on purpose: the server cannot observe the
 *  browser's codec support, so only the client can answer "will THIS device
 *  transcode?". `probe_unavailable` and `party_session` are assigned by the
 *  provider (probe error / shared party session); the rest come from
 *  `explainPlaybackMode`. */
export type PlaybackReason =
  | "direct_supported"
  | "remux_container"
  | "high_bit_depth"
  | "codec_unsupported"
  | "container_unsupported"
  | "probe_unavailable"
  | "party_session"
  | "playback_error";

export interface PlaybackExplanation {
  mode: Exclude<PlaybackMode, null>;
  reason: PlaybackReason;
}

/** Decide how an item plays AND why: direct when the browser plays the source
 *  container+codecs; remux (Direct Stream) when it can't play the container
 *  but the codecs are fMP4-remuxable; HLS (transcode) otherwise. */
export function explainPlaybackMode(
  video: HTMLVideoElement | null,
  summary: TechnicalSummary | null,
): PlaybackExplanation {
  // >8-bit sources never direct-play or remux (see `isHighBitDepth`).
  if (isHighBitDepth(summary)) return { mode: "hls", reason: "high_bit_depth" };
  if (canDirectPlay(video, summary)) return { mode: "direct", reason: "direct_supported" };
  if (canRemuxPlay(video, summary)) return { mode: "remux", reason: "remux_container" };
  // Direct play failed. A container the browser can't open natively but the
  // server can remux (`REMUXABLE_CONTAINERS`) still means the real gap is the
  // codecs, so only a container we can neither play nor remux is a container
  // gap.
  return {
    mode: "hls",
    reason: hasKnownContainer(summary) ? "codec_unsupported" : "container_unsupported",
  };
}
