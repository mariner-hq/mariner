import { useRef, useState } from "react";
import type { PointerEvent as ReactPointerEvent, KeyboardEvent as ReactKeyboardEvent } from "react";
import { formatTime } from "@/lib/format";
import { trickplayFrameAt, trickplayPreviewGeometry, type TrickplayManifest } from "@/features/player/lib/trickplay";
import { cn, cssVars } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface SeekBarProps {
  /** Content-time total (probed duration) — the full movie/episode length. */
  duration: number;
  /** Content-time playhead. */
  position: number;
  /** Content-time buffered edge. */
  buffered: number;
  /** Content-time offset of the session window (0 = from the beginning); the
   *  buffered region starts here, since earlier segments don't exist. */
  sessionStart: number;
  /** While a remux (Direct Stream) is still growing, the file isn't seekable
   *  yet (WI-5 v2) — the bar renders inert (no drag, no keyboard, muted
   *  colors) and the caller shows the "~1 min" hint. */
  disabled?: boolean;
  /** Trickplay manifest — when null (not generated, still fetching) the
   *  preview is just the timestamp, never an error state (design 07 P7.3). */
  trickplay: TrickplayManifest | null;
  onSeek: (seconds: number) => void;
}

/** Preview height in px — the width follows the manifest's thumb aspect.
 *  The preview is roughly twice the frame size so the seek thumbnails are
 *  actually useful on a TV-sized screen. */
const PREVIEW_HEIGHT = 112;

/**
 * Player seek bar — buffered segment, progress, thumb, trickplay preview (07).
 *
 * The hit area is a tall strip (the visual track is thin inside it) so the
 * bar is easy to grab; pointer capture turns click + drag into continuous
 * scrubbing, committed on release. Duration/position/buffered are content
 * time, so the bar always spans the full movie regardless of how much has
 * been transcoded; the buffered fill starts at `sessionStart` (the window
 * start) and far seeks restart the transcode server-side.
 */
export function SeekBar({ duration, position, buffered, sessionStart, disabled, trickplay, onSeek }: SeekBarProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const draggingRef = useRef(false);
  /** Time under the pointer while hovering (preview only). */
  const [hoverTime, setHoverTime] = useState<number | null>(null);
  /** Time the pointer is dragging to (visual only — committed on release). */
  const [scrubTime, setScrubTime] = useState<number | null>(null);

  const total = duration > 0 ? duration : 0;
  const displayTime = scrubTime ?? hoverTime ?? position;
  const progressPct = total > 0 ? (position / total) * 100 : 0;
  // The thumb follows the real playhead — and the drag position while
  // scrubbing. Hovering must NOT move it (only the preview box follows the
  // pointer).
  const thumbPct = total > 0 ? ((scrubTime ?? position) / total) * 100 : 0;
  const bufferedStartPct = total > 0 ? Math.min(100, Math.max(0, (sessionStart / total) * 100)) : 0;
  const bufferedEndPct = total > 0 ? Math.min(100, (buffered / total) * 100) : 0;
  const hoverPct = hoverTime != null && total > 0 ? (hoverTime / total) * 100 : 0;

  const frame = trickplay ? trickplayFrameAt(trickplay, displayTime) : null;
  // Preserve the thumb aspect ratio: scale the whole sprite to the preview
  // height, then the frame offsets scale by the same factor. A corrupt
  // manifest (non-finite/zero geometry) degrades to a time-only preview
  // (ADR-057).
  const geometry = trickplay ? trickplayPreviewGeometry(trickplay) : null;
  const previewScale = geometry ? PREVIEW_HEIGHT / geometry.thumbHeight : 0;
  const previewWidth = geometry ? Math.round(geometry.thumbWidth * previewScale) : 0;

  function timeFrom(clientX: number): number | null {
    const rect = trackRef.current?.getBoundingClientRect();
    if (!rect || rect.width === 0 || total <= 0) return null;
    const ratio = Math.min(1, Math.max(0, (clientX - rect.left) / rect.width));
    return ratio * total;
  }

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (disabled || total <= 0) return;
    event.preventDefault();
    draggingRef.current = true;
    event.currentTarget.setPointerCapture(event.pointerId);
    setScrubTime(timeFrom(event.clientX));
  };

  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const t = timeFrom(event.clientX);
    if (draggingRef.current) {
      setScrubTime(t);
    } else if (!disabled) {
      setHoverTime(t);
    }
  };

  const onPointerUp = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!draggingRef.current) return;
    draggingRef.current = false;
    const t = timeFrom(event.clientX);
    if (t != null) onSeek(t);
    setScrubTime(null);
  };

  const onKeyDown = (event: ReactKeyboardEvent<HTMLDivElement>) => {
    if (disabled) return;
    switch (event.key) {
      case "ArrowLeft":
      case "ArrowDown":
        event.preventDefault();
        onSeek(Math.max(0, position - 10));
        break;
      case "ArrowRight":
      case "ArrowUp":
        event.preventDefault();
        onSeek(Math.min(total, position + 10));
        break;
      case "PageDown":
        event.preventDefault();
        onSeek(Math.max(0, position - 60));
        break;
      case "PageUp":
        event.preventDefault();
        onSeek(Math.min(total, position + 60));
        break;
      case "Home":
        event.preventDefault();
        onSeek(0);
        break;
      case "End":
        event.preventDefault();
        onSeek(total);
        break;
    }
  };

  return (
    <div
      ref={trackRef}
      role="slider"
      aria-valuemin={0}
      aria-valuemax={Math.round(total)}
      aria-valuenow={Math.round(displayTime)}
      aria-valuetext={formatTime(displayTime)}
      aria-label={strings.player.seek}
      tabIndex={disabled ? -1 : 0}
      aria-disabled={disabled || undefined}
      className={cn(
        "group/seek relative h-4 w-full cursor-pointer touch-none select-none",
        // Inert while a remux is still growing — the muted look matches the
        // interaction guards (no drag, no keyboard).
        disabled && "opacity-60",
      )}
      onPointerDown={onPointerDown}
      onPointerMove={onPointerMove}
      onPointerUp={onPointerUp}
      onPointerCancel={() => {
        draggingRef.current = false;
        setScrubTime(null);
      }}
      onPointerLeave={() => {
        if (!draggingRef.current) setHoverTime(null);
      }}
      onKeyDown={onKeyDown}
    >
      {/* The visual track sits centered in the tall hit strip. */}
      <div className="absolute inset-x-0 top-1/2 h-1 -translate-y-1/2">
        <div className="absolute inset-0 rounded-full bg-white/20" />
        <div
          className="l-fill-left w-fill-width absolute inset-y-0 rounded-full bg-white/40"
          style={cssVars({
            "--fill-left": `${bufferedStartPct}%`,
            "--fill-width": `${Math.max(0, bufferedEndPct - bufferedStartPct)}%`,
          })}
        />
        <div
          className="w-fill absolute inset-y-0 left-0 rounded-full bg-accent-sea-glass"
          style={cssVars({ "--fill": `${progressPct}%` })}
        />
        <div
          className="l-fill absolute top-1/2 h-2.5 w-2.5 -translate-x-1/2 -translate-y-1/2 rounded-full bg-accent-sea-glass shadow transition-all duration-100 group-hover/seek:h-3.5 group-hover/seek:w-3.5"
          style={cssVars({ "--fill": `${thumbPct}%` })}
        />
      </div>

      {hoverTime !== null && (
        <div
          className={cn(
            "l-fill pointer-events-none absolute z-30 -translate-x-1/2 rounded-lg border border-outline-variant bg-surface-container-high p-1.5 shadow-2xl",
            // The frame preview is tall — clear the bar entirely; the
            // time-only box (no trickplay) sits closer.
            frame ? "-top-40" : "-top-24",
          )}
          style={cssVars({ "--fill": `${Math.min(96, Math.max(4, hoverPct))}%` })}
        >
          {frame && geometry && trickplay && (
            <div
              className="trickplay-preview rounded-md"
              style={cssVars({
                "--preview-width": `${previewWidth}px`,
                "--preview-height": `${PREVIEW_HEIGHT}px`,
                // Quoted: a URL with spaces/quotes would otherwise break the
                // CSS url() token.
                "--sprite-url": `url("${trickplay.sprite_url}")`,
                // The whole sprite is scaled to the preview size; the frame
                // offsets and grid scale by the same factor.
                "--sprite-size": `${geometry.tileColumns * previewWidth}px ${geometry.tileRows * PREVIEW_HEIGHT}px`,
                "--sprite-position": `-${frame.x * previewScale}px -${frame.y * previewScale}px`,
              })}
            />
          )}
          <p className={cn("text-center text-label-md text-on-surface", frame && "mt-1")}>{formatTime(hoverTime)}</p>
        </div>
      )}
    </div>
  );
}
