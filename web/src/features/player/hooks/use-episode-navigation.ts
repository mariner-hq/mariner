import { useNavigate } from "@tanstack/react-router";
import { useCallback, useMemo, useState } from "react";
import { usePreviousEpisode } from "@/features/player/hooks/use-episodes";
import { usePlayer } from "@/features/player/hooks/use-player";

/** Both manual choices and Next Up enter the normal route-driven session lifecycle. */
export function useEpisodeNavigation() {
  const navigate = useNavigate();
  const { item, season, party, nextUp, state, actions: { poke } } = usePlayer();
  const episodeId = !party?.active && item?.season_id && item.episode_number != null ? item.id : "";
  const { data: previous } = usePreviousEpisode(episodeId);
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

  const controls = useMemo(() => episodeId && season ? {
    previous: previous ? () => select(previous.id) : undefined,
    next: nextUp ? playNext : undefined,
    open: () => setDrawerItem(episodeId),
    expanded: drawerOpen,
  } : undefined, [episodeId, season, previous, nextUp, playNext, select, drawerOpen]);

  const drawer = drawerOpen && season ? {
    currentId: episodeId,
    currentSeason: season.season,
    showId: season.show.id,
    onClose: close,
    onSelect: select,
  } : null;
  return { controls, drawer, playNext };
}
