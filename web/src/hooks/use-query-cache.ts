import { useCallback, useSyncExternalStore } from "react";
import { hashKey, useQueryClient, type QueryKey } from "@tanstack/react-query";

/**
 * Read query data with reactivity to direct cache writes (setQueryData).
 *
 * Why this exists: TanStack's `useQuery` observer does not re-render on
 * cache writes in the current React 19.2 + React Query 5.101 stack (verified
 * empirically in this repo — the cache updates, the observer doesn't), while
 * refetch-driven updates (invalidateQueries) propagate fine. This hook
 * subscribes to the QueryCache directly (its public API), so optimistic
 * cache updates render everywhere. Prefer invalidateQueries-driven mutations
 * at the API swap; use this hook for the cache-write cases.
 */
export function useQueryCacheData<T>(queryKey: QueryKey): T | undefined {
  const queryClient = useQueryClient();
  const subscribe = useCallback(
    (onStoreChange: () => void) =>
      queryClient
        .getQueryCache()
        .subscribe((event) => {
          // Only wake consumers of this key — other cache activity must not
          // re-render them.
          if (hashKey(event.query.queryKey) === hashKey(queryKey)) onStoreChange();
        }),
    [queryClient, queryKey],
  );
  return useSyncExternalStore(subscribe, () => queryClient.getQueryData<T>(queryKey));
}
