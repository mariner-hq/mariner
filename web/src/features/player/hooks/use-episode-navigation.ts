import { useNavigate } from "@tanstack/react-router";
import { useCallback, useState } from "react";
import { useEpisodeNeighbour } from "@/features/player/hooks/use-episodes";
import { usePlayer } from "@/features/player/hooks/use-player";
import { useSeason } from "@/hooks/use-items";

export type EpisodeAction =
  | { status: "loading" | "unavailable" }
  | { status: "ready" | "retry"; run: () => void };

function episodeAction(
  query: ReturnType<typeof useEpisodeNeighbour>,
  select: (id: string) => void,
): EpisodeAction {
  const { data, isError, isFetching, refetch } = query;
  if (isError && !isFetching) return { status: "retry", run: () => void refetch() };
  if (data) return { status: "ready", run: () => select(data.id) };
  return { status: query.isPending || isFetching ? "loading" : "unavailable" };
}

/** Both manual choices and Next Up enter the normal route-driven session lifecycle. */
export function useEpisodeNavigation() {
  const navigate = useNavigate();
  const { item, party, nextUp, state, actions: { poke } } = usePlayer();
  const episodeId = !party?.active && item?.season_id && item.episode_number != null ? item.id : "";
  const previous = useEpisodeNeighbour(episodeId, "previous");
  // Observe the provider's existing request, including its retry state.
  const next = useEpisodeNeighbour(episodeId, "next", false);
  const seasonQuery = useSeason(item?.season_id ?? "", { enabled: false });
  const season = seasonQuery.data;
  const [drawerItem, setDrawerItem] = useState<string | null>(null);

  // An ended episode hands focus to Next Up. Dismissing the countdown
  // must not reopen an old browser over the player.
  const drawerOpen = drawerItem !== null && drawerItem === episodeId &&
    !state.nextUpVisible && !state.resumeOpen && !state.settingsOpen;
  if (drawerItem !== null && !drawerOpen) setDrawerItem(null);

  const close = useCallback(() => {
    poke();
    setDrawerItem(null);
  }, [poke]);
  const select = useCallback((id: string) => {
    if (party?.active) return;
    if (id === episodeId) return close();
    setDrawerItem(null);
    void navigate({ to: "/player/$id", params: { id } });
  }, [navigate, episodeId, party?.active, close]);
  const playNext = useCallback(() => {
    if (nextUp?.id) select(nextUp.id);
  }, [nextUp, select]);

  const browser: EpisodeAction = season
    ? { status: "ready", run: () => setDrawerItem(episodeId) }
    : seasonQuery.isError && !seasonQuery.isFetching
      ? { status: "retry", run: () => void seasonQuery.refetch() }
      : { status: "loading" };
  const controls = episodeId ? {
    previous: episodeAction(previous, select),
    next: episodeAction(next, select),
    browser,
    expanded: drawerOpen,
  } : undefined;

  const drawer = drawerOpen && season ? {
    currentId: episodeId,
    currentSeason: season.season,
    showId: season.show.id,
    onClose: close,
    onSelect: select,
  } : null;
  return { controls, drawer, playNext };
}
