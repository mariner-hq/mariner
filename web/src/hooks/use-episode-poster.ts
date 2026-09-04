import { useSeason, useShow } from "@/hooks/use-items";

/** The subset of an entry the episode-art fallback needs: its own art and its
 *  season id. Movies, shows, and albums have no `season_id`, so they
 *  short-circuit (their own art is the answer). `art_chain_resolved` is the
 *  server-side marker on home-feed payloads whose episode → season → show
 *  walk already happened — nothing is left to fetch. */
export interface EpisodeArtItem {
  poster_url?: string | null;
  backdrop_url?: string | null;
  season_id?: string | null;
  art_chain_resolved?: boolean;
}

/** The resolved poster + backdrop art for an entry, with the standard fallback
 *  chain applied independently to each: poster goes own → season → show; the
 *  backdrop goes own → season → show and finally falls back to the resolved
 *  poster (ADR-068 — the poster is the universal fallback). */
export interface EpisodeArt {
  poster: string | null;
  backdrop: string | null;
}

/** UI-only episode art fallback: an episode's own art, else its season's,
 *  else its show's — the same chain the season page applies to its hero and
 *  episode grid. No fetch happens when the episode already has art, and
 *  season/show lookups are cached per id, so a grid full of art-less episodes
 *  costs one season + one show fetch per unique season.
 *
 *  Home-feed payloads arrive with `art_chain_resolved` — the server already
 *  walked the chain, so this hook renders whatever art came along and never
 *  opens a follow-up season/show request (single-request home contract).
 *
 *  Episodes carry their (landscape) still in `poster_url`, so an episode's
 *  poster and backdrop both resolve from that same still — the wash stays
 *  landscape even without a dedicated backdrop. */
export function useEpisodeArt(item: EpisodeArtItem): EpisodeArt {
  const ownPoster = item.poster_url ?? null;
  const ownBackdrop = item.backdrop_url ?? null;
  // Only items without art of their own walk the season → show chain, and
  // only when the server has not already resolved it for this payload.
  const seasonId =
    item.art_chain_resolved || (ownPoster != null && ownBackdrop != null)
      ? ""
      : (item.season_id ?? "");
  const { data: seasonData } = useSeason(seasonId);
  const seasonPoster = seasonId ? (seasonData?.season.poster_url ?? null) : null;
  const seasonBackdrop = seasonId
    ? (seasonData?.season.backdrop_url ?? null)
    : null;
  // The season DTO only carries the show's id/title — fetch the show when the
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

/** The resolved poster for an entry — convenience wrapper for card grids. */
export function useEpisodePoster(item: EpisodeArtItem): string | null {
  return useEpisodeArt(item).poster;
}
