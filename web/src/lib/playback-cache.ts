import type { Query, QueryClient } from "@tanstack/react-query";
import { browseKeys, homeKeys, itemKeys, playerKeys, profileKeys, smartPlaylistKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type Snapshot = components["schemas"]["PlaybackSyncResponse"];

function watchedMembership({ queryKey: key }: Query) {
  return browseKeys.filtersWatched(key) || smartPlaylistKeys.mayFilterWatched(key);
}

export function acceptPlayback(cache: QueryClient, itemId: string, snapshot: Snapshot, base?: Snapshot) {
  const queryKey = itemKeys.playback(itemId, snapshot.viewer_id);
  const previous = cache.getQueryData<Snapshot>(queryKey);
  if (previous && (previous.viewer_id !== snapshot.viewer_id || previous.revision > snapshot.revision)) return false;
  void cache.cancelQueries({ queryKey });
  cache.setQueryData(queryKey, snapshot);
  const batches = { predicate: (query: Query) => playerKeys.includesEpisodeProgress(query.queryKey, itemId, snapshot.viewer_id) };
  void cache.cancelQueries(batches);
  void cache.invalidateQueries(batches);
  const before = previous ?? base;
  if (!before || Boolean(before.state?.completed) !== Boolean(snapshot.state?.completed)) {
    const memberships = { predicate: watchedMembership };
    void cache.cancelQueries(memberships);
    void cache.invalidateQueries(memberships);
  }
  if (snapshot.state?.completed) void cache.invalidateQueries({ queryKey: profileKeys.stats });
  refreshPlayback(cache);
  return true;
}

/** A first Home load has no cached data, so ordinary invalidation can join
 * the pre-save request. Cancel it explicitly before reading committed state. */
export function refreshPlayback(cache: QueryClient) {
  const home = { queryKey: homeKeys.feed };
  void cache.cancelQueries(home);
  void cache.invalidateQueries({ ...home, refetchType: "active" });
}
