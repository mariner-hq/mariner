import type { components } from "@/types/api";
import { makeItem } from "./item";

type LibraryItemResponse = components["schemas"]["LibraryItemResponse"];
type ItemResponse = components["schemas"]["ItemResponse"];

/** Build a movie/music library entry wrapping a playable item. */
export function makeLibraryItem(
  kind: "movie" | "music",
  overrides: Partial<ItemResponse> = {},
): Extract<LibraryItemResponse, { kind: "movie" | "music" }> {
  return { kind, item: makeItem(overrides) };
}

/** Build a movie library entry. */
export function makeMovieEntry(overrides: Partial<ItemResponse> = {}) {
  return makeLibraryItem("movie", overrides);
}

/** Build a music library entry. */
export function makeMusicEntry(overrides: Partial<ItemResponse> = {}) {
  return makeLibraryItem("music", overrides);
}
