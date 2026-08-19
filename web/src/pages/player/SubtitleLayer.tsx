import { memo, useEffect, useState } from "react";
import { usePlayer } from "@/hooks/use-player";
import { cn } from "@/lib/utils";
import { parseWebVtt, type VttCue } from "@/lib/webvtt";

export interface SubtitleLayerProps {
  /** The selected track's WebVTT URL, or null when subtitles are off (no
   *  forced track). */
  trackUrl: string | null;
  /** Manual sync offset in seconds (positive = subtitles appear earlier). */
  offset: number;
}

/** The VTT files are cached server-side and immutable per track — memoize
 *  the parsed result per URL so reselecting a track is instant. */
const CUE_CACHE = new Map<string, Promise<VttCue[]>>();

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
 */
export const SubtitleLayer = memo(function SubtitleLayer({ trackUrl, offset }: SubtitleLayerProps) {
  const { state } = usePlayer();
  const [cues, setCues] = useState<VttCue[] | null>(null);

  useEffect(() => {
    setCues(null);
    if (!trackUrl) return;
    let cancelled = false;
    const load = async () => {
      let pending = CUE_CACHE.get(trackUrl);
      if (!pending) {
        pending = fetch(trackUrl, { credentials: "include" })
          .then((res) => {
            if (!res.ok) throw new Error(`subtitle fetch failed: ${res.status}`);
            return res.text();
          })
          .then(parseWebVtt);
        CUE_CACHE.set(trackUrl, pending);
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
  }, [trackUrl]);

  if (!trackUrl || !cues) return null;
  const t = state.position + offset;
  const cue = cues.find((c) => t >= c.start && t < c.end);
  if (!cue) return null;

  // The user-chosen appearance (settings → subtitles → style). The ladder
  // shifted: small = the old normal (24px), normal = the old large (48px),
  // large = double the old large (96px).
  const style = state.subtitleStyle;
  const sizeClass = style.size === "sm" ? "text-2xl" : style.size === "lg" ? "text-8xl" : "text-5xl";
  const colorClass = style.color === "yellow" ? "text-yellow-300" : "text-white";
  const bgClass =
    style.background === "solid" ? "bg-black" : style.background === "none" ? "bg-transparent" : "bg-black/60";
  const bottomClass = style.position === "high" ? "bottom-[30%]" : "bottom-[15%]";
  const paddingClass = style.background === "none" ? "px-0 py-0" : "px-3 py-1.5";

  const textLines = cue.text.split("\n");
  return (
    <div className={cn("pointer-events-none absolute inset-x-0 z-[5] flex justify-center px-6", bottomClass)}>
      <div
        className={cn(
          "max-w-[80%] rounded-lg text-center font-medium leading-snug drop-shadow-lg",
          sizeClass,
          colorClass,
          bgClass,
          paddingClass,
        )}
      >
        {textLines.map((line, i) => (
          <span key={i}>
            {line}
            {i < textLines.length - 1 && <br />}
          </span>
        ))}
      </div>
    </div>
  );
});
