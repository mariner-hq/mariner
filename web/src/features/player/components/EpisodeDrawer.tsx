import { useEffect, useRef, useState } from "react";
import { Check, Film } from "lucide-react";
import { PlayerDrawer } from "@/features/player/components/PlayerDrawer";
import { useEpisodeProgress, useEpisodes, useEpisodeSeasons } from "@/features/player/hooks/use-episodes";
import { itemDisplayTitle } from "@/lib/item-title";
import { strings } from "@/lib/strings";
import { cn } from "@/lib/utils";
import type { components } from "@/types/api";

type Season = components["schemas"]["SeasonResponse"];
type Page = components["schemas"]["PaginatedItemsResponse"];
interface Selection {
  currentId: string | null;
  onSelect: (id: string) => void;
}

function EpisodeRows({ page, season, currentId, onSelect }: Selection & { page: Page; season: Season }) {
  const rows = page.items.filter(item => item.missing_since == null && item.episode_number != null);
  const progress = useEpisodeProgress(rows.map(item => item.id));
  const playing = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    playing.current?.scrollIntoView({ block: "center" });
  }, [currentId]);

  return rows.map(item => {
    const active = item.id === currentId;
    const state = progress.data?.get(item.id);
    const image = item.backdrop_url ?? item.poster_url ?? season.poster_url;
    const title = itemDisplayTitle(item);
    return (
      <button
        key={item.id}
        ref={active ? playing : undefined}
        type="button"
        aria-current={active || undefined}
        onClick={() => onSelect(item.id)}
        className={cn("flex w-full items-center gap-3 rounded-lg p-2 text-start hover:bg-surface-container",
          active && "bg-surface-container text-accent-sea-glass")}
      >
        <span className="flex aspect-video w-24 shrink-0 items-center justify-center overflow-hidden rounded bg-surface">
          {image ? <img src={image} alt="" loading="lazy" className="size-full object-cover" /> : <Film aria-hidden />}
        </span>
        <span className="flex min-w-0 flex-1 flex-col gap-1">
          <span className="text-label-md text-on-surface-variant">
            {item.episode_number != null && strings.detail.episodeNumber(season.season_number, item.episode_number)}
            {item.runtime != null && ` · ${strings.player.durationMinutes(item.runtime)}`}
          </span>
          <span className="line-clamp-2 text-body-md">{title}</span>
          {active && <span className="text-label-md">{strings.player.episodePlaying}</span>}
          {state?.completed ? (
            <span className="flex items-center gap-1 text-label-md">
              <Check className="size-4" aria-hidden />{strings.player.episodeWatched}
            </span>
          ) : state && state.duration_seconds > 0 && state.position_seconds > 0 && (
            <progress aria-label={title ?? undefined} className="h-1 w-full accent-accent-sea-glass"
              max={state.duration_seconds} value={state.position_seconds} />
          )}
        </span>
      </button>
    );
  });
}

function EpisodeList({ season, currentId, onSelect }: Selection & { season: Season }) {
  const episodes = useEpisodes(season.id, currentId);
  const pages = episodes.data?.pages;
  return (
    <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-2">
      {pages?.map(page => (
        <EpisodeRows key={page.offset} page={page} season={season} currentId={currentId} onSelect={onSelect} />
      ))}
      {episodes.isError ? (
        <button type="button" className="w-full p-3" onClick={() => {
          if (episodes.isFetchNextPageError) void episodes.fetchNextPage();
          else void episodes.refetch();
        }}>{strings.error.generic} {strings.player.retry}</button>
      ) : episodes.isPending || episodes.isFetchingNextPage ? (
        <p role="status">{strings.common.loading}</p>
      ) : episodes.hasNextPage ? (
        <button type="button" className="w-full p-3" onClick={() => void episodes.fetchNextPage()}>
          {strings.library.loadMore}
        </button>
      ) : !pages?.some(page => page.items.some(item => item.missing_since == null && item.episode_number != null)) && (
        <p role="status">{strings.player.noEpisodes}</p>
      )}
    </div>
  );
}

interface EpisodeDrawerProps extends Selection {
  currentSeason: Season;
  showId: string;
  onClose: () => void;
}

export function EpisodeDrawer({ currentSeason, showId, currentId, onSelect, onClose }: EpisodeDrawerProps) {
  const seasons = useEpisodeSeasons(showId);
  const [selected, setSelected] = useState(currentSeason.id);
  const season = seasons.data?.find(s => s.id === selected) ?? currentSeason;
  useEffect(() => {
    // Let the drawer's document-level focus trap handle Escape before the
    // player window shortcuts can exit fullscreen or change playback.
    const contain = (event: KeyboardEvent) => event.stopPropagation();
    document.addEventListener("keydown", contain);
    return () => document.removeEventListener("keydown", contain);
  }, []);
  return (
    <>
      <button type="button" tabIndex={-1} aria-hidden="true" onClick={onClose}
        className="pointer-events-auto absolute inset-0 z-30 bg-black/20" />
      <PlayerDrawer open onClose={onClose} title={strings.player.episodes}>
        <select
          aria-label={strings.show.seasonsLabel}
          value={season.id}
          onChange={event => setSelected(event.target.value)}
          className="m-3 rounded-lg bg-surface-container p-2 text-on-surface"
        >
          {(seasons.data?.length ? seasons.data : [currentSeason]).map(s =>
            <option key={s.id} value={s.id}>{strings.show.seasonMeta(s.season_number)}</option>)}
        </select>
        {seasons.isError && (
          <button type="button" onClick={() => void seasons.refetch()}>{strings.error.generic} {strings.player.retry}</button>
        )}
        <EpisodeList key={season.id} season={season}
          currentId={season.id === currentSeason.id ? currentId : null} onSelect={onSelect} />
      </PlayerDrawer>
    </>
  );
}
