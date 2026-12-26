import { DEFAULT_SUBTITLE_STYLE, type SubtitleStyle } from "@/features/player/hooks/use-player";
import type { PlaybackMode } from "@/features/player/lib/direct-play";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];
type PlaybackStateResponse = components["schemas"]["PlaybackStateResponse"];

/** Tolerates jsdom (no playback support) and autoplay rejections; the caller
 *  decides what failure means. */
export function attemptPlay(video: HTMLVideoElement): Promise<void> | undefined {
  try {
    return video.play();
  } catch {
    return undefined;
  }
}

/** Content position of media time 0; every media↔content mapping is
 *  `media time + anchor`. Direct is 0, remux is the requested start, HLS the
 *  session's effective start (the server clamps a near-end request, so the
 *  requested anchor would overshoot the true end); until the session mints,
 *  the requested start stands in. */
export function sessionWindowStart(
  mode: PlaybackMode,
  requestedStartSeconds: number | null,
  sessionReportedStartSeconds: number | undefined,
): number {
  if (mode === "direct") return 0;
  if (mode === "hls") return sessionReportedStartSeconds ?? (requestedStartSeconds ?? 0);
  return requestedStartSeconds ?? 0;
}

/** Whether a saved position is worth resuming; the server already applies its
 *  floor and marks near-end positions completed. */
export function isResumable(state: PlaybackStateResponse | null): boolean {
  return Boolean(state && !state.completed && state.position_seconds > 0 &&
    state.position_seconds < state.duration_seconds);
}

/** Validate a parsed localStorage value against SubtitleStyle; a stale app
 *  version or another app's key collision must not inject invalid values.
 *  Unknown fields fall back per-field instead of being cast. */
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
 *  intervals, so they never read a stale itemId/offset. */
export interface LiveState {
  itemId: string;
  /** Content-time offset of the session window; 0 for direct play. */
  startSeconds: number;
  /** 0 while unprobed. */
  totalDuration: number;
  /** Media-time length of the transcode window so far; for direct play, the
   *  full duration once metadata loads. */
  mediaWindowEnd: number;
  nextUp: ItemResponse | null;
  /** Whether the up-next lookup settled; `nextUp === null` before that means
   *  "unknown", not "no next episode". */
  nextUpFetched: boolean;
}

export const BASE_LIVE: LiveState = {
  itemId: "",
  startSeconds: 0,
  totalDuration: 0,
  mediaWindowEnd: 0,
  nextUp: null,
  nextUpFetched: false,
};
