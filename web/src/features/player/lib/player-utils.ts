import { DEFAULT_SUBTITLE_STYLE, type SubtitleStyle } from "@/features/player/hooks/use-player";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];

/** Play a media element, tolerating environments without playback support
 *  (jsdom) and autoplay-policy rejections — the caller decides what failure
 *  means (usually: keep the play button visible). */
export function attemptPlay(video: HTMLVideoElement): Promise<void> | undefined {
  try {
    return video.play();
  } catch {
    return undefined;
  }
}

/** The content-time anchor of the playing window — media time 0 maps to this
 *  content position, and every media↔content mapping (position, buffered
 *  edge, persisted position) is `media time + anchor`. Direct play seeks
 *  natively, so the anchor is 0. Remux (Direct Stream, WI-5 v2) anchors at
 *  the REQUESTED start — its stream URL carries it, so the anchor is exact
 *  there. HLS windows anchor at the minted session's EFFECTIVE start when
 *  the session exists: the server clamps/backs off a near-end request (skip
 *  credits, a scrub into the last seconds) to where real video still exists,
 *  and mapping media time against the REQUESTED anchor would overshoot the
 *  true end — the counter keeps running past the seek-bar total (MAR-049
 *  round-7 follow-up). While the session mints (nothing plays yet) the
 *  requested start stands in; party mode feeds the room's shared anchor
 *  through `requestedStartSeconds` already (its solo session is shadowed). */
export function sessionWindowStart(
  mode: PlaybackMode,
  requestedStartSeconds: number | null,
  sessionReportedStartSeconds: number | undefined,
): number {
  if (mode === "direct") return 0;
  if (mode === "hls") return sessionReportedStartSeconds ?? (requestedStartSeconds ?? 0);
  return requestedStartSeconds ?? 0;
}

/** Whether a saved position is worth offering to resume from. The server
 *  already applies the 5% floor and marks ≥95% positions completed, so any
 *  in-progress position is meaningful. */
export function isResumable(state: PlaybackStateResponse | null): boolean {
  return Boolean(state && !state.completed && state.position_seconds > 0);
}

/** Whether a subtitle track's format is servable (the server converts
 *  srt/ass/vtt to WebVTT; anything else 422s on fetch). */
export function isServableSubtitleFormat(format: string | undefined): boolean {
  return format === "srt" || format === "ass" || format === "vtt";
}

/** Validate a parsed localStorage value against the SubtitleStyle shape — a
 *  stale app version, a manual edit, or another app's key collision must
 *  never inject an invalid value. Unknown fields fall back per-field instead
 *  of casting (ADR-057: no type assertions as a substitute for runtime
 *  validation). */
export function sanitizeSubtitleStyle(value: unknown): SubtitleStyle {
  if (typeof value !== "object" || value === null) return DEFAULT_SUBTITLE_STYLE;
  const v = value as Record<string, unknown>;
  return {
    size: v.size === "sm" || v.size === "lg" ? v.size : "md",
    color: v.color === "yellow" ? "yellow" : "white",
    background: v.background === "solid" || v.background === "none" ? v.background : "translucent",
    position: v.position === "high" ? "high" : "low",
  };
}

/** Latest-value snapshot shared by the once-bound media handlers and save
 *  intervals, so they never close over a stale itemId/offset. */
export interface LiveState {
  itemId: string;
  /** Content-time offset of the current session window (0 = direct play). */
  startSeconds: number;
  /** Total duration in content seconds (probed); 0 while unknown. */
  totalDuration: number;
  /** Media-time length of the transcode window so far (grows); for direct
   *  play this is the full duration once metadata loads. */
  mediaWindowEnd: number;
  nextUp: ItemResponse | null;
}

export const BASE_LIVE: LiveState = {
  itemId: "",
  startSeconds: 0,
  totalDuration: 0,
  mediaWindowEnd: 0,
  nextUp: null,
};
