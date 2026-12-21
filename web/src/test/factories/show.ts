import type { components } from "@/types/api";

type ShowSummaryResponse = components["schemas"]["ShowSummaryResponse"];
type LibraryItemResponse = components["schemas"]["LibraryItemResponse"];

const defaults: ShowSummaryResponse = {
  id: "show-1",
  library_id: "lib-1",
  title: "Test Show",
  needs_review: false,
  created_at: 0,
  updated_at: 0,
};

export function makeShow(overrides: Partial<ShowSummaryResponse> = {}): ShowSummaryResponse {
  return { ...defaults, ...overrides };
}

/** Build a TV listing entry carrying the show summary and total episode count. */
export function makeTvEntry(
  overrides: Partial<{
    show: Partial<ShowSummaryResponse>;
    episode_count: number;
  }> = {},
): Extract<LibraryItemResponse, { kind: "tv" }> {
  const { show = {}, episode_count = 0 } = overrides;
  return {
    kind: "tv",
    show: makeShow(show),
    episode_count,
  };
}
