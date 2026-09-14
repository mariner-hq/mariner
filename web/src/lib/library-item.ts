import type { components } from "@/types/api";
import type { PosterCardData } from "@/components/media/PosterCard";

/** The tagged library browse entry — the only shape browse/listing surfaces
 *  return. Discriminate on `kind`, never on field sniffing. */
export type LibraryItemResponse = components["schemas"]["LibraryItemResponse"];
type ItemResponse = components["schemas"]["ItemResponse"];
type TvSeasonEntryResponse = components["schemas"]["TvSeasonEntryResponse"];

/** A TV entry — carries its full show → seasons → episodes subtree. */
export type TvEntry = Extract<LibraryItemResponse, { kind: "tv" }>;
/** A media (movie/music) entry — wraps a single playable item. */
export type MediaItemEntry = Extract<LibraryItemResponse, { kind: "movie" | "music" }>;

export function isTvEntry(entry: LibraryItemResponse): entry is TvEntry {
  return entry.kind === "tv";
}

/** Whether this entry is a playable media item (movie/music), not a show. */
export function isMediaEntry(entry: LibraryItemResponse): entry is MediaItemEntry {
  return entry.kind === "movie" || entry.kind === "music";
}

/** The entry's navigation id — the show id for TV, the item id otherwise. */
export function entryId(entry: LibraryItemResponse): string {
  return isTvEntry(entry) ? entry.show.id : entry.item.id;
}

/** The entry's display title, or null for an untiled movie/music item. */
export function entryTitle(entry: LibraryItemResponse): string | null {
  return isTvEntry(entry) ? entry.show.title : entry.item.title;
}

/** Number of episodes across a TV entry's seasons — `episode_count` no longer
 *  lives on ShowResponse, so it is derived from the seasons subtree. */
export function tvEpisodeCount(entry: TvEntry): number {
  return entry.seasons.reduce((n, season) => n + season.episodes.length, 0);
}

/** The playable item for a media entry — NULL for shows (a show has no single
 *  playable file, so callers hide play/download). */
export function entryItem(entry: LibraryItemResponse): ItemResponse | null {
  return isMediaEntry(entry) ? entry.item : null;
}

/** Map a tagged entry onto the poster-card surface. Movie/music unwraps the
 *  playable item; TV uses the show (its own art/title/year). */
export function entryPosterCard(entry: LibraryItemResponse): PosterCardData {
  return isTvEntry(entry) ? entry.show : entry.item;
}

/** Flatten a TV entry's per-season episodes into one list. */
export function tvEntryEpisodes(entry: TvEntry): ItemResponse[] {
  return entry.seasons.flatMap((season: TvSeasonEntryResponse) => season.episodes);
}

/**
 * The route a listing card opens: a TV entry opens its show page, every other
 * entry its item page. One place decides, so no surface re-derives it.
 */
export function entryRoute(entry: LibraryItemResponse): { to: "/show/$id" | "/item/$id"; id: string } {
  return isTvEntry(entry)
    ? { to: "/show/$id", id: entry.show.id }
    : { to: "/item/$id", id: entry.item.id };
}
