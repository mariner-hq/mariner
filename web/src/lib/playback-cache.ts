import type { QueryClient } from "@tanstack/react-query";
import { homeKeys, itemKeys, playerKeys, profileKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type Snapshot = components["schemas"]["PlaybackSyncResponse"];

export function acceptPlayback(cache: QueryClient, itemId: string, snapshot: Snapshot) {
  const queryKey = itemKeys.playback(itemId);
  const previous = cache.getQueryData<Snapshot>(queryKey);
  if (previous && (previous.viewer_id !== snapshot.viewer_id || previous.revision > snapshot.revision)) return;
  void cache.cancelQueries({ queryKey });
  cache.setQueryData(queryKey, snapshot);
  void cache.invalidateQueries({ predicate: query => playerKeys.includesEpisodeProgress(query.queryKey, itemId) });
  if (snapshot.state?.completed) void cache.invalidateQueries({ queryKey: profileKeys.stats });
  refreshPlayback(cache);
}

/** A first Home load has no cached data, so ordinary invalidation can join
 * the pre-save request. Cancel it explicitly before reading committed state. */
export function refreshPlayback(cache: QueryClient) {
  const home = { queryKey: homeKeys.feed };
  void cache.cancelQueries(home);
  void cache.invalidateQueries({ ...home, refetchType: "all" });
}
