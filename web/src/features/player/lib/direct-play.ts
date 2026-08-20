import type { components } from "@/types/api";

type TechnicalSummary = components["schemas"]["TechnicalSummaryResponse"];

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

/** Whether the browser can play the source file directly (no transcode). The
 *  decision is made under the hood — users never choose direct vs HLS. */
export function canDirectPlay(video: HTMLVideoElement | null, summary: TechnicalSummary | null): boolean {
  const mime = directPlayMime(summary);
  if (!video || !mime) return false;
  const codecs = [summary?.video_codec, summary?.audio_codec].filter(Boolean) as string[];
  const probes: string[] = [];
  if (codecs.length > 0) {
    // RFC 6381-mapped hints first; the raw names as a last resort for codecs
    // without a mapping that an engine happens to accept by simple name.
    probes.push(`${mime}; codecs="${codecs.map((c) => CODEC_HINTS[c.toLowerCase()] ?? c).join(", ")}"`);
    probes.push(`${mime}; codecs="${codecs.join(", ")}"`);
  } else {
    probes.push(mime);
  }
  try {
    return probes.some((probe) => video.canPlayType(probe) !== "");
  } catch {
    return false;
  }
}
