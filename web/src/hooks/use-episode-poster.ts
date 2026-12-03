import { useSeason, useShow } from "@/hooks/use-items";

/** The subset of an entry the art fallback needs. Movies, shows and albums have
 *  no `season_id` and short-circuit; `art_chain_resolved` marks a home-feed
 *  payload whose episode → season → show walk already happened server-side. */
export interface EpisodeArtItem {
  poster_url?: string | null;
  backdrop_url?: string | null;
  season_id?: string | null;
  art_chain_resolved?: boolean;
}

/** Resolved poster + backdrop, each with its own fallback: own → season → show,
 *  and the backdrop finally falls back to the resolved poster. */
export interface EpisodeArt {
  poster: string | null;
  backdrop: string | null;
}

/** Episode art fallback: own → season → show, matching the season page. No fetch
 *  when the episode has art, and lookups are cached per id (one season + one show
 *  fetch per unique season). Home-feed payloads arrive with `art_chain_resolved`
 *  (the server walked the chain), so no follow-up request is opened. An episode's
 *  landscape still lives in `poster_url`, so poster and backdrop share it. */
export function useEpisodeArt(item: EpisodeArtItem): EpisodeArt {
  const ownPoster = item.poster_url ?? null;
  const ownBackdrop = item.backdrop_url ?? null;
  // Only items missing their own art, and not already resolved server-side, walk
  // the season → show chain.
  const seasonId =
    item.art_chain_resolved || (ownPoster != null && ownBackdrop != null)
      ? ""
      : (item.season_id ?? "");
  const { data: seasonData } = useSeason(seasonId);
  const seasonPoster = seasonId ? (seasonData?.season.poster_url ?? null) : null;
  const seasonBackdrop = seasonId
    ? (seasonData?.season.backdrop_url ?? null)
    : null;
  // The season DTO only carries the show's id/title, so fetch the show when the
  // season also lacks art.
  const showId =
    seasonPoster != null && seasonBackdrop != null
      ? ""
      : (seasonData?.show.id ?? "");
  const { data: showData } = useShow(showId);

  const poster = ownPoster ?? seasonPoster ?? (showData?.show.poster_url ?? null);
  const backdrop =
    ownBackdrop ??
    seasonBackdrop ??
    (showData?.show.backdrop_url ?? null) ??
    poster;
  return { poster, backdrop };
}

export function useEpisodePoster(item: EpisodeArtItem): string | null {
  return useEpisodeArt(item).poster;
}
