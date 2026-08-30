import { DEFAULT_SUBTITLE_STYLE, type SubtitleStyle } from "@/features/player/hooks/use-player";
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
