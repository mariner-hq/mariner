import { memo, useCallback, useEffect, useRef, useState, type Ref } from "react";
import { ListVideo, RefreshCw, SkipBack, SkipForward } from "lucide-react";
import type { EpisodeAction } from "@/features/player/hooks/use-episode-navigation";
import { Captions, Maximize, Minimize, Pause, PictureInPicture, Play, RotateCcw, RotateCw, Settings, Volume2, VolumeX } from "lucide-react";
import { usePlayerPosition } from "@/features/player/hooks/use-player";
import { SeekBar } from "@/features/player/components/SeekBar";
import { formatTime } from "@/lib/format";
import { cn } from "@/lib/utils";
import { strings } from "@/lib/strings";
import type { TrickplayManifest } from "@/features/player/lib/trickplay";

export interface PlayerControlsProps {
  episodesTrigger?: Ref<HTMLButtonElement>;
  episodes?: {
    previous: EpisodeAction;
    next: EpisodeAction;
    browser: EpisodeAction;
    expanded: boolean;
  };
  playing: boolean;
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
  /** PiP minimizes the whole player; the button renders only once wired. */
  onTogglePip?: () => void;
  onToggleFullscreen: () => void;
  onReplay: () => void;
  onForward: () => void;
  className?: string;
}

/** Grace period after the pointer leaves the volume popup so the mouse can
 *  cross the gap to the slider without it vanishing. */
const VOLUME_HOVER_GRACE_MS = 350;

function EpisodeButton({ action, label, icon: Icon, expanded, ref }: {
  ref?: Ref<HTMLButtonElement>;
  action: EpisodeAction;
  label: string;
  icon: typeof SkipBack;
  expanded?: boolean;
}) {
  const browser = expanded !== undefined;
  const retry = action.status === "retry";
  const name = retry ? strings.player.retryEpisode(label) : label;
  return (
    <button
      ref={ref}
      type="button"
      aria-label={name}
      title={name}
      aria-busy={action.status === "loading"}
      aria-haspopup={browser && !retry ? "dialog" : undefined}
      aria-expanded={retry ? undefined : expanded}
      aria-disabled={action.status === "loading" || undefined}
      disabled={action.status === "unavailable"}
      onClick={"run" in action ? action.run : undefined}
      className={cn("text-on-media enabled:hover:text-on-media-accent disabled:opacity-40 aria-busy:opacity-40",
        browser ? "rounded-full p-2 hover:bg-on-media/10" : "p-1")}
    >
      {retry ? <RefreshCw className="size-5" /> : <Icon className={cn("size-5", !browser && "fill-current rtl:rotate-180")} />}
    </button>
  );
}

/** Bottom player control bar; reads position/duration/buffered from the
 *  telemetry context so the seek bar updates at 4 Hz without re-rendering the
 *  chrome above it. */
export const PlayerControls = memo(function PlayerControls({
  episodes,
  episodesTrigger,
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
  // Hover-intent: open instantly, close after a grace period (cancelled on
  // re-entry) so the pointer can travel from the icon to the slider; keyboard
  // focus opens it too.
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
        <p className="text-center text-label-md text-on-media/70">
          {strings.player.remuxPreparing}
        </p>
      )}

      <div className={cn("flex h-12 items-center justify-between", episodes && "max-md:h-auto max-md:flex-col max-md:gap-2")}>
        <div className={cn("flex items-center gap-3", episodes && "max-sm:flex-wrap max-sm:justify-center")}>
          {episodes && <EpisodeButton action={episodes.previous} label={strings.player.previousEpisode} icon={SkipBack} />}
          <button
            type="button"
            aria-label={playing ? strings.player.pause : strings.player.play}
            onClick={onTogglePlay}
            className="text-on-media transition-colors hover:text-on-media-accent"
          >
            {playing ? <Pause className="h-7 w-7 fill-current" /> : <Play className="h-7 w-7 fill-current" />}
          </button>
          {episodes && <EpisodeButton action={episodes.next} label={strings.player.nextEpisode} icon={SkipForward} />}
          <button
            type="button"
            aria-label={strings.player.replay}
            onClick={onReplay}
            className="hidden text-on-media transition-colors hover:text-on-media-accent sm:block"
          >
            <RotateCcw className="h-5 w-5" />
          </button>
          <button
            type="button"
            aria-label={strings.player.forward}
            onClick={onForward}
            className="hidden text-on-media transition-colors hover:text-on-media-accent sm:block"
          >
            <RotateCw className="h-5 w-5" />
          </button>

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
              className="text-on-media transition-colors hover:text-on-media-accent"
            >
              {muted || volume === 0 ? <VolumeX className="h-5 w-5" /> : <Volume2 className="h-5 w-5" />}
            </button>
            {/* Opacity + pointer-events keep the slider mounted but inert and
                aria-hidden while closed, so keyboard/AT cannot reach it; focus
                opens it, then one more Tab lands on the slider. */}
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

          <div className="flex items-center gap-1 text-numeral-data text-on-media/70">
            <span className="text-on-media">{strings.player.timeRange(formatTime(position), formatTime(duration))}</span>
          </div>
        </div>

        <div className="flex items-center gap-1">
          {episodes && (
            <EpisodeButton ref={episodesTrigger} action={episodes.browser} label={strings.player.episodes}
              icon={ListVideo} expanded={episodes.expanded} />
          )}
          <button
            type="button"
            aria-label={strings.player.settings}
            onClick={onOpenSettings}
            className="rounded-full p-2 text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent"
          >
            <Settings className="h-5 w-5" />
          </button>
          <button
            type="button"
            aria-label={strings.player.subtitles}
            onClick={onOpenSubtitles}
            className="rounded-full p-2 text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent"
          >
            <Captions className="h-5 w-5" />
          </button>
          {onTogglePip && (
            <button
              type="button"
              aria-label={strings.player.pip}
              onClick={onTogglePip}
              className="hidden rounded-full p-2 text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent md:block"
            >
              <PictureInPicture className="h-5 w-5" />
            </button>
          )}
          <button
            type="button"
            aria-label={isFullscreen ? strings.player.exitFullscreen : strings.player.fullscreen}
            onClick={onToggleFullscreen}
            className="ms-1 rounded-full p-2 text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent"
          >
            {isFullscreen ? <Minimize className="h-6 w-6" /> : <Maximize className="h-6 w-6" />}
          </button>
        </div>
      </div>
    </div>
  );
});
