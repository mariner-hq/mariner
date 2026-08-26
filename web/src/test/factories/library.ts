import type { components } from "@/types/api";

type LibraryResponse = components["schemas"]["LibraryResponse"];

const defaults: LibraryResponse = {
  id: "lib-1",
  name: "Movies",
  type: "movie",
  path: "/media/movies",
  last_scan_at: null,
  scan_status: "idle",
  enrichment_status: "idle",
  enrichment_done: 0,
  enrichment_total: 0,
  enrichment_failed: 0,
  enrichment_episodes_written: 0,
  probe_status: "idle",
  probe_done: 0,
  probe_total: 0,
  probe_failed: 0,
  item_count: 0,
  trickplay_enabled: true,
  created_at: 0,
  updated_at: 0,
};

/** Build a LibraryResponse with sensible defaults. Only override what differs. */
export function makeLibrary(overrides: Partial<LibraryResponse> = {}): LibraryResponse {
  return { ...defaults, ...overrides };
}
