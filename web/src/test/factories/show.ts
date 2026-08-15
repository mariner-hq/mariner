import type { components } from "@/types/api";

type ShowResponse = components["schemas"]["ShowResponse"];

const defaults: ShowResponse = {
  id: "show-1",
  library_id: "lib-1",
  title: "Test Show",
  episode_count: 0,
  created_at: 0,
  updated_at: 0,
};

/** Build a ShowResponse with sensible defaults. Only override what differs. */
export function makeShow(overrides: Partial<ShowResponse> = {}): ShowResponse {
  return { ...defaults, ...overrides };
}
