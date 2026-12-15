import { useRef, useState } from "react";
import type { PointerEvent as ReactPointerEvent, KeyboardEvent as ReactKeyboardEvent } from "react";
import { formatTime } from "@/lib/format";
import { trickplayFrameAt, trickplayPreviewGeometry, type TrickplayManifest } from "@/features/player/lib/trickplay";
import { cn, cssVars } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface SeekBarProps {
  /** Content-time total (full item length, not the session window). */
  duration: number;
  position: number;
  buffered: number;
  /** Content-time offset of the session window; buffered fill starts here (no earlier segments). */
  sessionStart: number;
  /** While a remux (Direct Stream) is still growing the file isn't seekable
   *  yet, so the bar renders inert and the caller shows the "~1 min" hint. */
  disabled?: boolean;
  /** Null while ungenerated or fetching — the preview shows only the timestamp, never an error. */
  trickplay: TrickplayManifest | null;
  onSeek: (seconds: number) => void;
}

/** Width follows the thumb aspect; twice the frame size keeps previews useful on a TV. */
const PREVIEW_HEIGHT = 112;

/**
 * Tall hit strip with a thin visual track (easy to grab); pointer capture makes
 * click + drag continuous scrubbing, committed on release. Everything is content
 * time, so the bar spans the whole item, and a far seek restarts the transcode.
 */
export function SeekBar({ duration, position, buffered, sessionStart, disabled, trickplay, onSeek }: SeekBarProps) {
  const trackRef = useRef<HTMLDivElement>(null);
  const draggingRef = useRef(false);
  const [hoverTime, setHoverTime] = useState<number | null>(null);
  /** Drag target — visual only until release commits it. */
  const [scrubTime, setScrubTime] = useState<number | null>(null);

  const total = duration > 0 ? duration : 0;
  const displayTime = scrubTime ?? hoverTime ?? position;
  const progressPct = total > 0 ? (position / total) * 100 : 0;
  // The thumb follows the playhead and the drag position; hovering must NOT
  // move it (only the preview box follows the pointer).
  const thumbPct = total > 0 ? ((scrubTime ?? position) / total) * 100 : 0;
  const bufferedStartPct = total > 0 ? Math.min(100, Math.max(0, (sessionStart / total) * 100)) : 0;
  const bufferedEndPct = total > 0 ? Math.min(100, (buffered / total) * 100) : 0;
  const hoverPct = hoverTime != null && total > 0 ? (hoverTime / total) * 100 : 0;

  const frame = trickplay ? trickplayFrameAt(trickplay, displayTime) : null;
  // Preserve the thumb aspect ratio: scale the whole sprite to the preview
  // height, then the frame offsets scale by the same factor. Corrupt manifest
  // geometry (non-finite/zero) degrades to a time-only preview.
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
      dir="ltr"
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
            // The frame preview is tall — clear the bar; the time-only box sits closer.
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
                // Quoted: a URL with spaces/quotes would break the CSS url() token.
                "--sprite-url": `url("${trickplay.sprite_url}")`,
                // The whole sprite is scaled to the preview size; offsets scale likewise.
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
