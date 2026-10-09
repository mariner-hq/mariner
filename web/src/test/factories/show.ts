import type { components } from "@/types/api";

type ShowResponse = components["schemas"]["ShowResponse"];
type LibraryItemResponse = components["schemas"]["LibraryItemResponse"];
type SeasonResponse = components["schemas"]["SeasonResponse"];
type ItemResponse = components["schemas"]["ItemResponse"];

const defaults: ShowResponse = {
  id: "show-1",
  library_id: "lib-1",
  title: "Test Show",
  needs_review: false,
  created_at: 0,
  updated_at: 0,
};

/** Build a ShowResponse with sensible defaults. Only override what differs. */
export function makeShow(overrides: Partial<ShowResponse> = {}): ShowResponse {
  return { ...defaults, ...overrides };
}

/** Defaults for a TV library entry's season + its episodes. */
const seasonDefaults: SeasonResponse = {
  id: "season-1",
  show_id: "show-1",
  season_number: 1,
  needs_review: false,
  created_at: 0,
  updated_at: 0,
};

/** Build a TV library entry carrying its show → seasons → episodes subtree.
 *  The episode count is derived, not stored on the show. */
export function makeTvEntry(
  overrides: Partial<{
    show: ShowResponse;
    seasons: {
      season?: Partial<SeasonResponse>;
      episodes: ItemResponse[];
    }[];
  }> = {},
): Extract<LibraryItemResponse, { kind: "tv" }> {
  const { show = makeShow(), seasons = [] } = overrides;
  return {
    kind: "tv",
    show,
    seasons: seasons.map(({ season = {}, episodes = [] }) => ({
      season: { ...seasonDefaults, show_id: show.id, ...season },
      episodes,
    })),
  };
}
