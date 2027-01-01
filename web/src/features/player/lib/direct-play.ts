import type { components } from "@/types/api";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

/** How an item plays: `direct` = the source itself, `remux` = Direct Stream
 *  (stream-copy to mp4, no re-encode), `hls` = adaptive transcode; `null` = undecided. */
export type PlaybackMode = "direct" | "remux" | "hls" | null;

/** Container → MIME base for `canPlayType`; ffprobe reports comma-joined
 *  aliases, so every part is checked. */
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

const AUDIO_MIME: Record<string, string> = {
  mp3: "audio/mpeg",
  flac: "audio/flac",
  wav: "audio/wav",
  aac: "audio/aac",
  ogg: "audio/ogg",
  mov: "audio/mp4",
  mp4: "audio/mp4",
  m4a: "audio/mp4",
  webm: "audio/webm",
};

function audioOnly(summary: TechnicalSummary | null): boolean {
  return Boolean(summary?.audio_codec && !summary.video_codec);
}

/** Bare container MIME for the probed source, or null if unsupported. Codecs
 *  are appended by the caller so the probe never carries two `codecs=`. */
export function directPlayMime(summary: TechnicalSummary | null): string | null {
  if (!summary?.container) return null;
  const types = audioOnly(summary) ? AUDIO_MIME : CONTAINER_MIME;
  return (
    summary.container
      .split(",")
      .map((part) => types[part.trim()])
      .find(Boolean) ?? null
  );
}

/** RFC 6381 hints for `canPlayType`: engines reject simple names like
 *  `"h264"` in the codecs parameter even when they can play the stream. */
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

/** `canPlayType` probes: RFC 6381 hints first, raw names as a last resort. */
function probesFor(mime: string, codecs: string[]): string[] {
  if (codecs.length > 0) {
    return [
      `${mime}; codecs="${codecs.map((c) => CODEC_HINTS[c.toLowerCase()] ?? c).join(", ")}"`,
      `${mime}; codecs="${codecs.join(", ")}"`,
    ];
  }
  return [mime];
}

/** A thrown `canPlayType` (exotic codecs string) means "can't play", not a crash. */
function acceptsAny(video: HTMLVideoElement, probes: string[]): boolean {
  try {
    return probes.some((probe) => video.canPlayType(probe) !== "");
  } catch {
    return false;
  }
}

/** Whether the browser plays the source directly; users never choose direct vs HLS. */
export function canDirectPlay(video: HTMLVideoElement | null, summary: TechnicalSummary | null): boolean {
  const mime = directPlayMime(summary);
  if (!video || !mime) return false;
  const codecs = [summary?.video_codec, summary?.audio_codec].filter(Boolean) as string[];
  // MP3 and PCM WAV are identified by their MIME; RFC 6381 video-container
  // codec strings reject otherwise playable files in some browsers.
  if (mime === "audio/mpeg" || mime === "audio/wav") return acceptsAny(video, [mime]);
  return acceptsAny(video, probesFor(mime, codecs));
}

/** Codec pairs the server's remux path (`-c copy` → fMP4) can carry; must
 *  mirror `TranscodeService::remuxable_pair` or the player requests a refused remux. */
const REMUXABLE_PAIRS: Record<string, string[]> = {
  h264: ["aac", "mp3"],
  hevc: ["aac"],
  av1: ["opus"],
  vp9: ["opus"],
};

/** Source containers the remux path accepts; mirrors
 *  `REMUXABLE_SOURCE_CONTAINERS`. mp4/mov sources are direct-play's job and
 *  rejected server-side, so the client must reject them too. */
const REMUXABLE_CONTAINERS = ["matroska", "webm", "avi", "flv"];

/** Mirrors `TranscodeService::can_remux`: the container guard plus the
 *  codec-pair check (video-only sources included). */
export function remuxableCodecs(summary: TechnicalSummary | null, selectingAudio = false): boolean {
  if (!summary) return false;
  const containerTokens = (summary.container ?? "")
    .split(",")
    .map((t) => t.trim().toLowerCase());
  const native = containerTokens.some((t) => t === "mp4" || t === "mov");
  if (native ? !selectingAudio : !containerTokens.some((t) => REMUXABLE_CONTAINERS.includes(t))) return false;
  const video = summary.video_codec?.toLowerCase();
  const audio = summary.audio_codec?.toLowerCase();
  if (!video) return false;
  if (audio) return (REMUXABLE_PAIRS[video] ?? []).includes(audio);
  return true; // video-only source
}

/** Remux stream URL; the server re-validates the codecs and serves the cached
 *  fMP4 through Range. `startSeconds` anchors the job at a playhead so a
 *  resume or far seek starts instantly instead of blocking. */
export function remuxStreamUrl(
  itemId: string,
  summary: TechnicalSummary | null,
  startSeconds = 0,
  audioIndex?: number,
): string {
  const params = new URLSearchParams({ container: "mp4" });
  if (summary?.video_codec) params.set("video_codec", summary.video_codec);
  if (summary?.audio_codec) params.set("audio_codec", summary.audio_codec);
  if (audioIndex !== undefined) params.set("audio_index", String(audioIndex));
  if (startSeconds > 0) params.set("start_seconds", String(startSeconds));
  return `/api/v1/items/${itemId}/stream?${params.toString()}`;
}

/** Whether the browser can play the remux target; an engine that rejects
 *  `hvc1` still goes to HLS. */
export function canRemuxPlay(video: HTMLVideoElement | null, summary: TechnicalSummary | null, selectingAudio = false): boolean {
  if (!video || !remuxableCodecs(summary, selectingAudio)) return false;
  const codecs = [summary?.video_codec, summary?.audio_codec].filter(Boolean) as string[];
  return acceptsAny(video, probesFor("video/mp4", codecs));
}

/** Whether the probed source has >8-bit video. Native high-bit-depth decode is
 *  unreliable (Chromium renders 10-bit AV1 as black video with working audio),
 *  so these go to HLS — the transcode always outputs 8-bit H.264. */
function isHighBitDepth(summary: TechnicalSummary | null): boolean {
  const fmt = summary?.video_pix_fmt?.toLowerCase() ?? "";
  // 10/12-bit ffmpeg formats carry these suffixes; 8-bit formats match none.
  return /(10le|12le|10be|12be|p01[026]|yuv420p1[02]|yuv422p1[02]|yuv444p1[02])/.test(fmt);
}

/** Whether the container is natively playable or remuxable — distinguishes a
 *  container gap from a codec gap in the HLS reason. */
function hasKnownContainer(summary: TechnicalSummary | null): boolean {
  if (directPlayMime(summary)) return true;
  const tokens = (summary?.container ?? "").split(",").map((token) => token.trim().toLowerCase());
  return tokens.some((token) => REMUXABLE_CONTAINERS.includes(token));
}

/** Why an item plays the way it does; client-derived because the server cannot
 *  observe browser codec support. `probe_unavailable` and `party_session` are
 *  provider-assigned, the rest come from `explainPlaybackMode`. */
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

/** Decide the mode and reason: direct when playable, remux when the codecs are
 *  fMP4-remuxable, HLS otherwise. */
export function explainPlaybackMode(
  video: HTMLVideoElement | null,
  summary: TechnicalSummary | null,
  selectingAudio = false,
): PlaybackExplanation {
  // >8-bit sources never direct-play or remux (see `isHighBitDepth`).
  if (isHighBitDepth(summary)) return { mode: "hls", reason: "high_bit_depth" };
  if (!selectingAudio && canDirectPlay(video, summary)) return { mode: "direct", reason: "direct_supported" };
  if ((!selectingAudio || summary?.audio_codec) && canRemuxPlay(video, summary, selectingAudio)) return { mode: "remux", reason: "remux_container" };
  // Not direct-playable: if the container is known, the real gap is codecs.
  return {
    mode: "hls",
    reason: hasKnownContainer(summary) ? "codec_unsupported" : "container_unsupported",
  };
}
