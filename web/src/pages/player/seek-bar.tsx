import { useRef, useState } from "react";
import { formatTime } from "@/lib/format";
import { TRICKPLAY_INTERVAL_SECONDS, trickplayFrameUrl } from "@/lib/art";
import { ArtImage } from "@/components/ui/art-image";
import { cssVars } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface SeekBarProps {
  duration: number;
  position: number;
  /** Seconds buffered ahead (render width only). */
  buffered: number;
  previewSeed: string;
  onSeek: (seconds: number) => void;
}

/** Player seek bar — buffered segment, progress, thumb, trickplay preview (07). */
export function SeekBar({ duration, position, buffered, previewSeed, onSeek }: SeekBarProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const [hoverTime, setHoverTime] = useState<number | null>(null);

  const progressPct = duration > 0 ? (position / duration) * 100 : 0;
  const bufferedPct = duration > 0 ? Math.min(100, (buffered / duration) * 100) : 0;
  const hoverPct = hoverTime != null && duration > 0 ? (hoverTime / duration) * 100 : 0;
  const frameIndex = hoverTime != null ? Math.floor(hoverTime / TRICKPLAY_INTERVAL_SECONDS) : null;

  function ratioFrom(clientX: number): number {
    const rect = trackRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0 || duration <= 0) return 0;
    return Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
  }

  return (
    <div
      ref={trackRef}
      role="slider"
      aria-valuemin={0}
      aria-valuemax={Math.round(duration)}
      aria-valuenow={Math.round(position)}
      aria-valuetext={formatTime(position)}
      aria-label={strings.player.seek}
      tabIndex={0}
      className="group/seek relative h-1 w-full cursor-pointer rounded-full transition-height duration-100 hover:h-1.5"
      onMouseMove={(event) => setHoverTime(ratioFrom(event.clientX) * duration)}
      onMouseLeave={() => setHoverTime(null)}
      onClick={(event) => onSeek(ratioFrom(event.clientX) * duration)}
      onKeyDown={(event) => {
        switch (event.key) {
          case "ArrowLeft":
          case "ArrowDown":
            event.preventDefault();
            onSeek(Math.max(0, position - 10));
            break;
          case "ArrowRight":
          case "ArrowUp":
            event.preventDefault();
            onSeek(Math.min(duration, position + 10));
            break;
          case "PageDown":
            event.preventDefault();
            onSeek(Math.max(0, position - 60));
            break;
          case "PageUp":
            event.preventDefault();
            onSeek(Math.min(duration, position + 60));
            break;
          case "Home":
            event.preventDefault();
            onSeek(0);
            break;
          case "End":
            event.preventDefault();
            onSeek(duration);
            break;
        }
      }}
    >
      <div className="absolute inset-0 rounded-full bg-white/20" />
      <div className="w-fill absolute inset-y-0 left-0 rounded-full bg-white/40" style={cssVars({ "--fill": `${bufferedPct}%` })} />
      <div
        className="w-fill absolute inset-y-0 left-0 rounded-full bg-accent-sea-glass"
        style={cssVars({ "--fill": `${progressPct}%` })}
      />
      <div
        className="l-fill absolute top-1/2 h-3 w-3 -translate-x-1/2 -translate-y-1/2 scale-0 rounded-full bg-accent-sea-glass shadow transition-transform duration-100 group-hover/seek:scale-100"
        style={cssVars({ "--fill": `${progressPct}%` })}
      />

      {hoverTime !== null && frameIndex !== null && (
        <div
          className="l-fill pointer-events-none absolute -top-24 z-30 -translate-x-1/2 rounded-lg border border-outline-variant bg-surface-container-high p-1.5 shadow-2xl"
          style={cssVars({ "--fill": `${Math.min(96, Math.max(4, hoverPct))}%` })}
        >
          <ArtImage
            src={trickplayFrameUrl(previewSeed, frameIndex)}
            alt=""
            className="h-14 w-24 rounded-md object-cover"
          />
          <p className="mt-1 text-center text-label-md text-on-surface">{formatTime(hoverTime)}</p>
        </div>
      )}
    </div>
  );
}
