import { useEffect, useLayoutEffect, useRef, useState } from "react";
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

function isPlayable(item: Page["items"][number]) {
  return item.missing_since == null && item.episode_number != null;
}

/** Keep the same button focused while a retry clears the query's error state. */
function DrawerRetry({ query, label, target }: {
  query: { isError: boolean; refetch: () => Promise<{ isSuccess: boolean }> };
  label: string;
  target: () => HTMLElement | null;
}) {
  const [retrying, setRetrying] = useState(false);
  if (!query.isError && !retrying) return null;
  return (
    <button type="button" className="w-full p-2 text-label-md" aria-busy={retrying} aria-disabled={retrying}
      onClick={event => {
        if (retrying) return;
        const button = event.currentTarget;
        setRetrying(true);
        void query.refetch().then(result => {
          if (result.isSuccess && document.activeElement === button) target()?.focus();
          setRetrying(false);
        });
      }}>
      {retrying ? strings.common.loading : `${label} · ${strings.player.retry}`}
    </button>
  );
}

function EpisodeRows({ page, season, currentId, onSelect }: Selection & { page: Page; season: Season }) {
  const rows = page.items.filter(isPlayable);
  const group = useRef<HTMLDivElement>(null);
  const [seen, setSeen] = useState(() => typeof IntersectionObserver === "undefined");
  useEffect(() => {
    if (seen || !group.current) return;
    // Finding a late episode walks catalog pages. Only fetch watch history
    // for a page when it enters the drawer's viewport.
    const observer = new IntersectionObserver(entries => {
      if (entries.some(entry => entry.isIntersecting)) setSeen(true);
    });
    observer.observe(group.current);
    return () => observer.disconnect();
  }, [seen]);
  const progress = useEpisodeProgress(seen ? rows.map(item => item.id) : []);
  const playing = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    playing.current?.scrollIntoView({ block: "center" });
  }, [currentId]);

  const buttons = rows.map(item => {
    const active = item.id === currentId;
    const state = progress.data?.get(item.id);
    const image = item.backdrop_url ?? item.poster_url ?? season.poster_url;
    const title = itemDisplayTitle(item);
    return (
      <button
        key={item.id}
        data-episode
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
  return (
    <div ref={group}>
      <DrawerRetry query={progress} label={strings.player.progressUnavailable}
        target={() => group.current?.querySelector<HTMLButtonElement>("[data-episode]") ?? null} />
      {buttons}
    </div>
  );
}

function EpisodeList({ season, currentId, onSelect }: Selection & { season: Season }) {
  const episodes = useEpisodes(season.id, currentId);
  const pages = episodes.data?.pages;
  const list = useRef<HTMLDivElement>(null);
  const pendingFocus = useRef<number | null>(null);
  const more = useRef<HTMLButtonElement>(null);
  useLayoutEffect(() => {
    const index = pendingFocus.current;
    if (index === null || episodes.isFetching) return;
    pendingFocus.current = null;
    if (document.activeElement !== more.current && document.activeElement !== document.body) return;
    const target = list.current?.querySelectorAll<HTMLButtonElement>("[data-episode]")[index];
    (target ?? more.current ?? list.current)?.focus();
  }, [pages, episodes.isFetching]);

  function load() {
    if (episodes.isFetching) return;
    pendingFocus.current = list.current?.querySelectorAll("[data-episode]").length ?? 0;
    if (episodes.isError && !episodes.isFetchNextPageError) void episodes.refetch();
    else void episodes.fetchNextPage();
  }

  return (
    <div ref={list} tabIndex={-1} className="min-h-0 flex-1 overflow-y-auto overscroll-contain p-2">
      {pages?.map(page => (
        <EpisodeRows key={page.offset} page={page} season={season} currentId={currentId} onSelect={onSelect} />
      ))}
      {episodes.isError || episodes.hasNextPage || episodes.isPending ? (
        <button ref={more} type="button" className="w-full p-3" onClick={load}
          aria-disabled={episodes.isFetching || episodes.isPending} aria-busy={episodes.isFetching}>
          {episodes.isPaused ? strings.error.offlineBanner : episodes.isFetching ? strings.common.loading : episodes.isError
            ? <>{strings.error.generic} {strings.player.retry}</> : strings.pagination.loadMore}
        </button>
      ) : !pages?.some(page => page.items.some(isPlayable)) && (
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
  const selector = useRef<HTMLSelectElement>(null);
  const [selected, setSelected] = useState(currentSeason.id);
  const season = seasons.data?.find(s => s.id === selected) ?? currentSeason;
  return (
    <>
      <button type="button" tabIndex={-1} aria-hidden="true" onClick={onClose}
        className="pointer-events-auto absolute inset-0 z-30 bg-black/20" />
      <PlayerDrawer open onClose={onClose} title={strings.player.episodes}>
        <select
          ref={selector}
          aria-label={strings.show.seasonsLabel}
          value={season.id}
          onChange={event => setSelected(event.target.value)}
          className="m-3 rounded-lg bg-surface-container p-2 text-on-surface"
        >
          {(seasons.data?.length ? seasons.data : [currentSeason]).map(s =>
            <option key={s.id} value={s.id}>{strings.show.seasonMeta(s.season_number)}</option>)}
        </select>
        <DrawerRetry query={seasons} label={strings.error.generic} target={() => selector.current} />
        <EpisodeList key={season.id} season={season}
          currentId={season.id === currentSeason.id ? currentId : null} onSelect={onSelect} />
      </PlayerDrawer>
    </>
  );
}
