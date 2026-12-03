import type { components } from "@/types/api";
import type { PosterCardData } from "@/components/media/PosterCard";

/** The only shape browse/listing surfaces return. Discriminate on `kind`,
 *  never on field sniffing. */
export type LibraryItemResponse = components["schemas"]["LibraryItemResponse"];
type ItemResponse = components["schemas"]["ItemResponse"];
type TvSeasonEntryResponse = components["schemas"]["TvSeasonEntryResponse"];

/** Carries its full show → seasons → episodes subtree. */
export type TvEntry = Extract<LibraryItemResponse, { kind: "tv" }>;
export type MediaItemEntry = Extract<LibraryItemResponse, { kind: "movie" | "music" }>;

export function isTvEntry(entry: LibraryItemResponse): entry is TvEntry {
  return entry.kind === "tv";
}

export function isMediaEntry(entry: LibraryItemResponse): entry is MediaItemEntry {
  return entry.kind === "movie" || entry.kind === "music";
}

/** The show id for TV, the item id otherwise. */
export function entryId(entry: LibraryItemResponse): string {
  return isTvEntry(entry) ? entry.show.id : entry.item.id;
}

export function entryTitle(entry: LibraryItemResponse): string | null {
  return isTvEntry(entry) ? entry.show.title : entry.item.title;
}

/** Derived from the seasons subtree — `episode_count` is not on the show. */
export function tvEpisodeCount(entry: TvEntry): number {
  return entry.seasons.reduce((n, season) => n + season.episodes.length, 0);
}

/** NULL for shows, which have no single playable file; callers hide play/download. */
export function entryItem(entry: LibraryItemResponse): ItemResponse | null {
  return isMediaEntry(entry) ? entry.item : null;
}

/** Movie/music unwraps the playable item; TV uses the show's art/title/year. */
export function entryPosterCard(entry: LibraryItemResponse): PosterCardData {
  return isTvEntry(entry) ? entry.show : entry.item;
}

export function tvEntryEpisodes(entry: TvEntry): ItemResponse[] {
  return entry.seasons.flatMap((season: TvSeasonEntryResponse) => season.episodes);
}

/** TV opens the show page, everything else the item page. One place decides,
 *  so no surface re-derives it. */
export function entryRoute(entry: LibraryItemResponse): { to: "/show/$id" | "/item/$id"; id: string } {
  return isTvEntry(entry)
    ? { to: "/show/$id", id: entry.show.id }
    : { to: "/item/$id", id: entry.item.id };
}
