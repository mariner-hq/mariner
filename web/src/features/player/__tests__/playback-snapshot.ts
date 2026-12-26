import type { components } from "@/types/api";

export function snapshot(
  state: components["schemas"]["PlaybackStateResponse"] | null = null,
  revision = state ? 1 : 0,
): components["schemas"]["PlaybackSyncResponse"] {
  return {
    state, revision, viewer_id: "viewer", outcome: "current",
    version: 1, batch_limit: 50, transport_read_only: true,
  };
}
