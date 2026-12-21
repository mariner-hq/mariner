import type { components } from "@/types/api";
import type { PosterCardData } from "@/components/media/PosterCard";

/** The only shape browse/listing surfaces return. Discriminate on `kind`,
 *  never on field sniffing. */
export type LibraryItemResponse = components["schemas"]["LibraryItemResponse"];
type ItemSummaryResponse = components["schemas"]["ItemSummaryResponse"];

/** Carries the show summary and total episode count, never its episode subtree. */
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

/** Total episodes on the show's listing entry, without shipping the subtree. */
export function tvEpisodeCount(entry: TvEntry): number {
  return entry.episode_count;
}

/** NULL for shows, which have no single playable file; callers hide play/download. */
export function entryItem(entry: LibraryItemResponse): ItemSummaryResponse | null {
  return isMediaEntry(entry) ? entry.item : null;
}

/** Movie/music unwraps the playable item; TV uses the show's art/title/year. */
export function entryPosterCard(entry: LibraryItemResponse): PosterCardData {
  return isTvEntry(entry) ? entry.show : entry.item;
}

/** TV opens the show page, everything else the item page. One place decides,
 *  so no surface re-derives it. */
export function entryRoute(entry: LibraryItemResponse): { to: "/show/$id" | "/item/$id"; id: string } {
  return isTvEntry(entry)
    ? { to: "/show/$id", id: entry.show.id }
    : { to: "/item/$id", id: entry.item.id };
}
