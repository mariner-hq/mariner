import { memo, useCallback, useEffect, useRef, useState } from "react";
import { Captions, Maximize, Minimize, Pause, PictureInPicture, Play, RotateCcw, RotateCw, Settings, Volume2, VolumeX } from "lucide-react";
import { usePlayerPosition } from "@/features/player/hooks/use-player";
import { SeekBar } from "@/features/player/components/SeekBar";
import { formatTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { TrickplayManifest } from "@/features/player/lib/trickplay";

export interface PlayerControlsProps {
  playing: boolean;
  /** Trickplay manifest for seek-preview thumbnails (null hides them). */
  trickplay: TrickplayManifest | null;
  volume: number;
  muted: boolean;
  isFullscreen: boolean;
  onTogglePlay: () => void;
  onSeek: (seconds: number) => void;
  onVolumeChange: (volume: number) => void;
  onToggleMute: () => void;
  onOpenSettings: () => void;
  onOpenSubtitles: () => void;
  /** PiP minimizes the whole player — the button renders only once wired. */
  onTogglePip?: () => void;
  onToggleFullscreen: () => void;
  onReplay: () => void;
  onForward: () => void;
  className?: string;
}

/** How long the volume popup stays open after the pointer leaves it, so the
 *  mouse can cross the gap to the slider without the popup vanishing. */
const VOLUME_HOVER_GRACE_MS = 350;

/** Bottom player control bar — seek + transport + settings (07 main controls).
 *  Reads position/duration/buffered from the high-frequency telemetry context
 *  so the seek bar updates at 4 Hz without re-rendering the chrome above it. */
export const PlayerControls = memo(function PlayerControls({
  playing,
  trickplay,
  volume,
  muted,
  isFullscreen,
  onTogglePlay,
  onSeek,
  onVolumeChange,
  onToggleMute,
  onOpenSettings,
  onOpenSubtitles,
  onTogglePip,
  onToggleFullscreen,
  onReplay,
  onForward,
  className,
}: PlayerControlsProps) {
  const { position, buffered, duration, sessionStart, seekingDisabled } = usePlayerPosition();
  // Hover-intent for the volume popup: opening is instant, closing waits a
  // grace period (cancelled on re-entry) so the pointer can travel from the
  // icon to the slider. Keyboard focus opens it too (the input stays in the
  // tab order).
  const [volumeOpen, setVolumeOpen] = useState(false);
  const volumeCloseTimer = useRef<ReturnType<typeof setTimeout> | null>(null);
  const openVolume = useCallback(() => {
    if (volumeCloseTimer.current) clearTimeout(volumeCloseTimer.current);
    setVolumeOpen(true);
  }, []);
  const closeVolumeDelayed = useCallback(() => {
    if (volumeCloseTimer.current) clearTimeout(volumeCloseTimer.current);
    volumeCloseTimer.current = setTimeout(() => setVolumeOpen(false), VOLUME_HOVER_GRACE_MS);
  }, []);
  useEffect(() => () => {
    if (volumeCloseTimer.current) clearTimeout(volumeCloseTimer.current);
  }, []);

  return (
    <div className={cn("flex w-full flex-col gap-3", className)}>
      <SeekBar
        duration={duration}
        position={position}
        buffered={buffered}
        sessionStart={sessionStart}
        disabled={seekingDisabled}
        trickplay={trickplay}
        onSeek={onSeek}
      />

      {seekingDisabled && (
        <p className="text-center text-label-md text-on-surface-variant">
          {strings.player.remuxPreparing}
        </p>
      )}

      <div className="flex h-12 items-center justify-between">
        <div className="flex items-center gap-3">
          <button
            type="button"
            aria-label={playing ? strings.player.pause : strings.player.play}
            onClick={onTogglePlay}
            className="text-on-surface transition-colors hover:text-accent-sea-glass"
          >
            {playing ? <Pause className="h-7 w-7 fill-current" /> : <Play className="h-7 w-7 fill-current" />}
          </button>
          <button
            type="button"
            aria-label={strings.player.replay}
            onClick={onReplay}
            className="hidden text-on-surface transition-colors hover:text-accent-sea-glass sm:block"
          >
            <RotateCcw className="h-5 w-5" />
          </button>
          <button
            type="button"
            aria-label={strings.player.forward}
            onClick={onForward}
            className="hidden text-on-surface transition-colors hover:text-accent-sea-glass sm:block"
          >
            <RotateCw className="h-5 w-5" />
          </button>

          {/* Volume — a vertical popup slider (hover/focus to open) with a
              hover grace period, so the mouse can cross the gap to the track
              without the popup vanishing. Min at the bottom, louder upward. */}
          <div
            className="relative"
            onMouseEnter={openVolume}
            onMouseLeave={closeVolumeDelayed}
          >
            <button
              type="button"
              aria-label={muted ? strings.player.unmute : strings.player.mute}
              onClick={onToggleMute}
              onFocus={openVolume}
              onBlur={closeVolumeDelayed}
              className="text-on-surface transition-colors hover:text-accent-sea-glass"
            >
              {muted || volume === 0 ? <VolumeX className="h-5 w-5" /> : <Volume2 className="h-5 w-5" />}
            </button>
            {/* Popup — gated by opacity + pointer-events (not display) so the
                slider stays mounted, but inert + aria-hidden while closed: an
                invisible control must not be reachable by keyboard or announced
                by screen readers. Keyboard users open it by tabbing to the mute
                button (onFocus opens the popup), then one more Tab lands on the
                now-visible slider. */}
            <div
              inert={!volumeOpen}
              aria-hidden={volumeOpen ? undefined : true}
              className={cn(
                "absolute bottom-full left-1/2 mb-2 w-12 -translate-x-1/2 rounded-xl bg-surface-container-high p-3 shadow-lg transition-opacity duration-100",
                volumeOpen ? "pointer-events-auto opacity-100" : "pointer-events-none opacity-0",
              )}
            >
              <input
                type="range"
                min={0}
                max={100}
                value={muted ? 0 : volume}
                onChange={(event) => onVolumeChange(Number(event.target.value))}
                onFocus={openVolume}
                onBlur={closeVolumeDelayed}
                aria-label={strings.player.volume}
                className="volume-slider h-36 w-full cursor-pointer accent-accent-sea-glass"
              />
            </div>
          </div>

          <div className="flex items-center gap-1 text-numeral-data text-on-surface-variant">
            <span className="text-on-surface">{strings.player.timeRange(formatTime(position), formatTime(duration))}</span>
          </div>
        </div>

        <div className="flex items-center gap-1">
          <button
            type="button"
            aria-label={strings.player.settings}
            onClick={onOpenSettings}
            className="rounded-full p-2 text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
          >
            <Settings className="h-5 w-5" />
          </button>
          <button
            type="button"
            aria-label={strings.player.subtitles}
            onClick={onOpenSubtitles}
            className="rounded-full p-2 text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
          >
            <Captions className="h-5 w-5" />
          </button>
          {onTogglePip && (
            <button
              type="button"
              aria-label={strings.player.pip}
              onClick={onTogglePip}
              className="hidden rounded-full p-2 text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass md:block"
            >
              <PictureInPicture className="h-5 w-5" />
            </button>
          )}
          <button
            type="button"
            aria-label={isFullscreen ? strings.player.exitFullscreen : strings.player.fullscreen}
            onClick={onToggleFullscreen}
            className="ml-1 rounded-full p-2 text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass"
          >
            {isFullscreen ? <Minimize className="h-6 w-6" /> : <Maximize className="h-6 w-6" />}
          </button>
        </div>
      </div>
    </div>
  );
});
