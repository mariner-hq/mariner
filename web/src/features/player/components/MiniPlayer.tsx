import { memo, useCallback } from "react";
import { Maximize, Pause, Play, X } from "lucide-react";
import { useNavigate } from "@tanstack/react-router";
import { usePlayer } from "@/features/player/hooks/use-player";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";

/** Floating bar over the provider-owned video while the player is minimized
 *  (PiP); the video keeps playing and the app stays browsable behind it.
 *  Memoized because it reads no per-tick values, so 4 Hz position re-renders
 *  bail out here. */
export const MiniPlayer = memo(function MiniPlayer() {
  const navigate = useNavigate();
  const { item, season, party, state, actions } = usePlayer();
  const { togglePlay, closeMini, exitMini } = actions;

  const restore = useCallback(() => {
    if (!item) return;
    exitMini();
    void navigate({ to: "/player/$id", params: { id: item.id } });
  }, [item, exitMini, navigate]);

  // Episodes lead with their show anchor; party's server-composed label wins.
  const itemName = item ? (itemDisplayTitle(item) ?? "") : "";
  const episodeLabel =
    item?.season_id != null && item.episode_number != null && season
      ? strings.detail.episodeNumber(season.season.season_number, item.episode_number)
      : "";
  const title =
    party?.itemTitle ??
    (episodeLabel && season
      ? strings.player.episodeTitle(season.show.title, episodeLabel, itemName || undefined)
      : itemName);

  return (
    <div className="absolute inset-0">
      {/* Click-to-restore convenience gesture; the bar's restore button is the
          accessible path, so this overlay is aria-hidden. */}
      <div
        aria-hidden="true"
        className="absolute inset-0 cursor-pointer"
        onClick={restore}
      />
      <div className="pointer-events-none absolute inset-x-0 bottom-0 flex items-center gap-1 bg-linear-to-t from-black/80 via-black/40 to-transparent p-2">
        <p className="min-w-0 flex-1 truncate text-label-md text-on-media">{title}</p>
        <button
          type="button"
          aria-label={state.playing ? strings.player.pause : strings.player.play}
          onClick={togglePlay}
          className="pointer-events-auto rounded-full p-1.5 text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent"
        >
          {state.playing ? <Pause className="h-4 w-4 fill-current" /> : <Play className="h-4 w-4 fill-current" />}
        </button>
        <button
          type="button"
          aria-label={strings.player.miniRestore}
          onClick={restore}
          className="pointer-events-auto rounded-full p-1.5 text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent"
        >
          <Maximize className="h-4 w-4" />
        </button>
        <button
          type="button"
          aria-label={strings.player.miniClose}
          onClick={closeMini}
          className="pointer-events-auto rounded-full p-1.5 text-on-media transition-colors hover:bg-on-media/10 hover:text-on-media-accent"
        >
          <X className="h-4 w-4" />
        </button>
      </div>
    </div>
  );
});
