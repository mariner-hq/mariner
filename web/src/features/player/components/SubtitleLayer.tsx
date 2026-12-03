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
  itemId: string;
  trackId: string | null;
  /** Manual sync offset in seconds; positive shows subtitles earlier. */
  offset: number;
  /** Optional track source: the authenticated player omits it, the guest
   *  passes a token-scoped fetch. */
  fetchTrack?: (itemId: string, trackId: string) => Promise<string>;
  /** Optional appearance; the guest player has no profile preferences to read. */
  style?: SubtitleStyle;
}

/** VTT files are immutable per track, so the parsed result is memoized per
 *  track; the bound keeps a long session from caching every track. */
const CUE_CACHE = new Map<string, Promise<VttCue[]>>();
const CUE_CACHE_MAX = 8;

/** Authenticated track source through the generated client; VTT needs
 *  `parseAs: "text"`. */
async function fetchAuthTrack(itemId: string, trackId: string): Promise<string> {
  const res = await client.subtitles.items.subtitles.getById.get(itemId, trackId, {
    parseAs: "text",
  });
  // The spec declares the body as `text/vtt: unknown`, so narrow at the
  // trust boundary instead of casting.
  if (res.error != null || typeof res.data !== "string") {
    throw new Error("subtitle fetch failed");
  }
  return res.data;
}

/** Binary search for the cue whose [start, end) contains `t`. WebVTT defines
 *  document order as chronological, so this is O(log N) per position tick. */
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
 * Custom subtitle overlay driven by the player's content-time position,
 * replacing native `<track>` elements: those cannot be lifted off the video's
 * bottom edge and can show a stale cue after a seek. Reads the player contexts
 * when present and accepts props for the guest player, which supplies its own
 * position and token-scoped source.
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

  const sizeClass = style.size === "sm" ? "text-2xl" : style.size === "lg" ? "text-8xl" : "text-5xl";
  const colorClass = style.color === "yellow" ? "text-yellow-300" : "text-white";
  const bgClass =
    style.background === "solid" ? "bg-black" : style.background === "none" ? "bg-transparent" : "bg-black/60";
  // Anchor heights are design-system values, not arbitrary classes.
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
