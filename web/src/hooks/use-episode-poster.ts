import { useSeason, useShow } from "@/hooks/use-items";

/** The subset of an entry the episode-art fallback needs: its own poster and
 *  its season id. Movies, shows, and albums have no `season_id`, so they
 *  short-circuit (their own poster is the answer). */
export interface EpisodeArtItem {
  poster_url?: string | null;
  season_id?: string | null;
}

/** UI-only episode art fallback (no server change): an episode's own poster,
 *  else its season's poster, else its show's poster — the same chain the
 *  season page applies to its hero and episode grid. No fetch happens when
 *  the episode already has art, and season/show lookups are cached per id, so
 *  a grid full of poster-less episodes costs one season + one show fetch per
 *  unique season. */
export function useEpisodePoster(item: EpisodeArtItem): string | null {
  const own = item.poster_url ?? null;
  // Only episodes without art of their own walk the season → show chain.
  const seasonId = own == null ? (item.season_id ?? "") : "";
  const { data: seasonData } = useSeason(seasonId);
  const seasonPoster = seasonId ? (seasonData?.season.poster_url ?? null) : null;
  // The season DTO only carries the show's id/title — fetch the show for its
  // poster when the season also lacks art.
  const showId = seasonPoster != null ? "" : (seasonData?.show.id ?? "");
  const { data: showData } = useShow(showId);
  return own ?? seasonPoster ?? (showData?.show.poster_url ?? null);
}
