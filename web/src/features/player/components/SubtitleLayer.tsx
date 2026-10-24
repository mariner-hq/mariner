import { memo, useContext, useEffect, useState } from "react";
import { client } from "@/lib/client";
import {
  DEFAULT_SUBTITLE_STYLE,
  PlayerContext,
  PlayerPositionContext,
  type SubtitleStyle,
} from "@/features/player/hooks/use-player";
import { cn } from "@/lib/utils";
import { parseWebVtt, type VttCue } from "@/features/player/lib/webvtt";

export interface SubtitleLayerProps {
  /** The item whose subtitles are playing. */
  itemId: string;
  /** The effective track's id, or null when subtitles are off (no forced
   *  track). */
  trackId: string | null;
  /** Manual sync offset in seconds (positive = subtitles appear earlier). */
  offset: number;
  /** Optional data source. The authenticated player omits it (the client
   *  defaults below); the guest player passes a token-scoped fetch. */
  fetchTrack?: (itemId: string, trackId: string) => Promise<string>;
  /** Optional appearance. Defaults to the provider's style (auth) or the
   *  built-in default (guest, which has no profile preferences). */
  style?: SubtitleStyle;
}

/** The VTT files are cached server-side and immutable per track — memoize
 *  the parsed result per track so reselecting a track is instant. Bounded so
 *  a long SPA session never accumulates every track ever watched. */
const CUE_CACHE = new Map<string, Promise<VttCue[]>>();
const CUE_CACHE_MAX = 8;

/** Default (authenticated) track source — through the generated client,
 *  parseAs text (VTT is not JSON). */
async function fetchAuthTrack(itemId: string, trackId: string): Promise<string> {
  const res = await client.subtitles.items.subtitles.getById.get(itemId, trackId, {
    parseAs: "text",
  });
  // The spec declares the body as `text/vtt: unknown` — narrow it at the
  // trust boundary instead of casting.
  if (res.error != null || typeof res.data !== "string") {
    throw new Error("subtitle fetch failed");
  }
  return res.data;
}

/** Binary search for the cue whose [start, end) contains `t`. The parser
 *  emits cues in document order, which WebVTT defines as chronological, so
 *  an O(log N) search replaces a linear scan on every position tick. */
function findActiveCue(cues: VttCue[], t: number): VttCue | undefined {
  let lo = 0;
  let hi = cues.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const cue = cues[mid];
    if (t < cue.start) {
      hi = mid - 1;
    } else if (t >= cue.end) {
      lo = mid + 1;
    } else {
      return cue;
    }
  }
  return undefined;
}

/**
 * Custom subtitle renderer — a positioned overlay driven by the player's
 * content-time position, replacing native `<track>` elements.
 *
 * Native tracks were abandoned because (a) they render flush against the
 * video's bottom edge with no CSS-legal way to lift them without cropping
 * the picture, and (b) after a seek, browsers can lag which cue is active
 * (the "subtitle falls out of sync after seeking" bug). Rendering cues
 * ourselves gives full position control and instant seek correctness, and a
 * manual sync offset (settings → subtitles) for mis-timed sources.
 *
 * Reads the player contexts when present (authenticated player) and accepts
 * props for the guest player, which has its own position provider and a
 * token-scoped track source.
 */
export const SubtitleLayer = memo(function SubtitleLayer({
  itemId,
  trackId,
  offset,
  fetchTrack,
  style: styleOverride,
}: SubtitleLayerProps) {
  const player = useContext(PlayerContext);
  const positionContext = useContext(PlayerPositionContext);
  const position = positionContext?.position ?? 0;
  const style = styleOverride ?? player?.state.subtitleStyle ?? DEFAULT_SUBTITLE_STYLE;
  const [cues, setCues] = useState<VttCue[] | null>(null);

  useEffect(() => {
    setCues(null);
    if (!trackId) return;
    let cancelled = false;
    const load = async () => {
      const key = `${itemId}/${trackId}`;
      let pending = CUE_CACHE.get(key);
      if (!pending) {
        pending = (fetchTrack ?? fetchAuthTrack)(itemId, trackId).then(parseWebVtt);
        if (CUE_CACHE.size >= CUE_CACHE_MAX) {
          const oldest = CUE_CACHE.keys().next().value;
          if (oldest) CUE_CACHE.delete(oldest);
        }
        CUE_CACHE.set(key, pending);
      }
      try {
        const parsed = await pending;
        if (!cancelled) setCues(parsed);
      } catch {
        // A missing/failed track is not an error state — subtitles just hide.
        if (!cancelled) setCues(null);
      }
    };
    void load();
    return () => {
      cancelled = true;
    };
  }, [itemId, trackId, fetchTrack]);

  if (!trackId || !cues) return null;
  const t = position + offset;
  const cue = findActiveCue(cues, t);
  if (!cue) return null;

  // The user-chosen appearance (settings → subtitles → style). The ladder
  // shifted: small = the old normal (24px), normal = the old large (48px),
  // large = double the old large (96px).
  const sizeClass = style.size === "sm" ? "text-2xl" : style.size === "lg" ? "text-8xl" : "text-5xl";
  const colorClass = style.color === "yellow" ? "text-yellow-300" : "text-white";
  const bgClass =
    style.background === "solid" ? "bg-black" : style.background === "none" ? "bg-transparent" : "bg-black/60";
  // Named utilities — the anchor heights are design-system values,
  // not one-off arbitrary classes.
  const bottomClass = style.position === "high" ? "subtitle-anchor-high" : "subtitle-anchor-low";
  const paddingClass = style.background === "none" ? "px-0 py-0" : "px-3 py-1.5";

  const textLines = cue.text.split("\n");
  return (
    <div className={cn("pointer-events-none absolute inset-x-0 z-overlay flex justify-center px-6", bottomClass)}>
      <div
        className={cn(
          "max-w-subtitle rounded-lg text-center font-medium leading-snug drop-shadow-lg",
          sizeClass,
          colorClass,
          bgClass,
          paddingClass,
        )}
      >
        {textLines.map((line, i) => (
          // eslint-disable-next-line react/no-array-index-key -- subtitle lines are ordered text, not entities
<span key={i}>
            {line}
            {i < textLines.length - 1 && <br />}
          </span>
        ))}
      </div>
    </div>
  );
});
