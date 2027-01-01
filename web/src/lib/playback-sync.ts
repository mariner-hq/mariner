import type { components } from "@/types/api";

// randomUUID is unavailable on plain HTTP LAN origins.
export function mutationId() {
  if (window.isSecureContext) return crypto.randomUUID();
  return "xxxxxxxx-xxxx-4xxx-yxxx-xxxxxxxxxxxx".replace(/[xy]/g, (digit) => {
    const value = crypto.getRandomValues(new Uint8Array(1))[0];
    return (digit === "x" ? value & 15 : (value & 3) | 8).toString(16);
  });
}

export function validSnapshot(
  value: components["schemas"]["PlaybackSyncResponse"],
  viewerId: string,
  itemId: string,
) {
  if (!viewerId || value.viewer_id !== viewerId || value.version !== 1 || value.transport_read_only !== true ||
      !Number.isSafeInteger(value.revision) || value.revision < 0) return false;
  const state = value.state;
  if (state === null) return true;
  return Boolean(state) && value.revision > 0 && state.media_item_id === itemId &&
    typeof state.completed === "boolean" && Number.isSafeInteger(state.updated_at) &&
    Number.isFinite(state.duration_seconds) && state.duration_seconds >= 0 &&
    state.duration_seconds <= 31_536_000 && Number.isFinite(state.position_seconds) &&
    state.position_seconds >= 0 && state.position_seconds <= state.duration_seconds;
}
