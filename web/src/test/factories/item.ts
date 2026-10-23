import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

const defaults: ItemResponse = {
  id: "item-1",
  library_id: "lib-1",
  path: "/media/movies/movie.mkv",
  title: "Test Item",
  updated_at: 0,
  size: 1,
  mtime: 0,
  missing_since: null,
  created_at: 0,
  has_overrides: false,
  needs_review: false,
  art_chain_resolved: false,
  genres: [],
  cast: [],
  crew: [],
  trailers: [],
  companies: [],
  favorited: false,
};

/** Build an ItemResponse with sensible defaults. Only override what differs. */
export function makeItem(overrides: Partial<ItemResponse> = {}): ItemResponse {
  return { ...defaults, ...overrides };
}
