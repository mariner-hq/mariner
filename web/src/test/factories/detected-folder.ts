import type { components } from "@/types/api";

type DetectedFolderResponse = components["schemas"]["DetectedFolderResponse"];

const defaults: DetectedFolderResponse = {
  path: "/media/movies",
  type: "movie",
  size_bytes: 100,
  item_count: 3,
};

/** Build a DetectedFolderResponse with sensible defaults. */
export function makeDetectedFolder(
  overrides: Partial<DetectedFolderResponse> = {},
): DetectedFolderResponse {
  return { ...defaults, ...overrides };
}
