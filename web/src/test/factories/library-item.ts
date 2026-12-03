import type { components } from "@/types/api";
import { makeItem } from "./item";

type LibraryItemResponse = components["schemas"]["LibraryItemResponse"];
type ItemResponse = components["schemas"]["ItemResponse"];

export function makeLibraryItem(
  kind: "movie" | "music",
  overrides: Partial<ItemResponse> = {},
): Extract<LibraryItemResponse, { kind: "movie" | "music" }> {
  return { kind, item: makeItem(overrides) };
}

export function makeMovieEntry(overrides: Partial<ItemResponse> = {}) {
  return makeLibraryItem("movie", overrides);
}

export function makeMusicEntry(overrides: Partial<ItemResponse> = {}) {
  return makeLibraryItem("music", overrides);
}
