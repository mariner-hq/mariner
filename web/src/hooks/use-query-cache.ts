import { useCallback, useSyncExternalStore } from "react";
import { hashKey, useQueryClient, type QueryKey } from "@tanstack/react-query";

/** Read query data with reactivity to direct cache writes (setQueryData).
 *  TanStack's `useQuery` observer does not re-render on those in this React 19 +
 *  React Query 5 stack, while refetch-driven updates propagate — so this
 *  subscribes to the QueryCache itself. Prefer invalidateQueries where possible. */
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
