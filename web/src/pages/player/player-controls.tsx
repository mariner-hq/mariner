import { memo } from "react";
import { Captions, Maximize, Minimize, Pause, PictureInPicture, Play, RotateCcw, RotateCw, Settings, Volume2, VolumeX } from "lucide-react";
import { SeekBar } from "@/pages/player/seek-bar";
import { formatTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";

export interface PlayerControlsProps {
  playing: boolean;
  position: number;
  duration: number;
  buffered: number;
  previewSeed: string;
  volume: number;
  muted: boolean;
  isFullscreen: boolean;
  /** PiP needs a real <video> element — disabled until streaming lands. */
  pipDisabled?: boolean;
  onTogglePlay: () => void;
  onSeek: (seconds: number) => void;
  onVolumeChange: (volume: number) => void;
  onToggleMute: () => void;
  onOpenSettings: () => void;
  onOpenSubtitles: () => void;
  onTogglePip: (() => void) | undefined;
  onToggleFullscreen: () => void;
  onReplay: () => void;
  onForward: () => void;
  className?: string;
}

/** Bottom player control bar — seek + transport + settings (07 main controls). */
export const PlayerControls = memo(function PlayerControls({
  playing,
  position,
  duration,
  buffered,
  previewSeed,
  volume,
  muted,
  isFullscreen,
  pipDisabled,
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
  return (
    <div className={cn("flex w-full flex-col gap-3", className)}>
      <SeekBar duration={duration} position={position} buffered={buffered} previewSeed={previewSeed} onSeek={onSeek} />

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

          <div className="group/vol relative">
            <button
              type="button"
              aria-label={muted ? strings.player.unmute : strings.player.mute}
              onClick={onToggleMute}
              className="text-on-surface transition-colors hover:text-accent-sea-glass"
            >
              {muted || volume === 0 ? <VolumeX className="h-5 w-5" /> : <Volume2 className="h-5 w-5" />}
            </button>
            {/* Volume popup — gated by opacity + pointer-events (not display)
                so the slider stays in the tab order and keyboard users can
                reach it via focus-within. */}
            <div className="absolute bottom-full left-1/2 mb-2 flex h-24 w-8 -translate-x-1/2 flex-col items-center justify-end rounded-full bg-surface-container-high p-2 pb-3 opacity-0 shadow-lg transition-opacity duration-100 pointer-events-none group-hover/vol:pointer-events-auto group-hover/vol:opacity-100 group-focus-within/vol:pointer-events-auto group-focus-within/vol:opacity-100">
              <input
                type="range"
                min={0}
                max={100}
                value={muted ? 0 : volume}
                onChange={(event) => onVolumeChange(Number(event.target.value))}
                aria-label={strings.player.volume}
                className="h-16 w-1.5 cursor-pointer accent-accent-sea-glass [writing-mode:vertical-lr] [direction:rtl]"
              />
            </div>
          </div>

          <div className="flex items-center gap-1 text-numeral-data text-on-surface-variant">
            <span className="text-on-surface">{formatTime(position)}</span>
            <span aria-hidden="true">/</span>
            <span>{formatTime(duration)}</span>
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
          <button
            type="button"
            aria-label={strings.player.pip}
            aria-disabled={pipDisabled || undefined}
            disabled={pipDisabled}
            onClick={onTogglePip}
            className="hidden rounded-full p-2 text-on-surface transition-colors hover:bg-surface-variant/50 hover:text-accent-sea-glass disabled:pointer-events-none disabled:opacity-40 md:block"
          >
            <PictureInPicture className="h-5 w-5" />
          </button>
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
