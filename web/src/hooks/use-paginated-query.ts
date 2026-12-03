import { useEffect, useRef, useState } from "react";
import { keepPreviousData, useQuery, useQueryClient, type QueryKey } from "@tanstack/react-query";

/** One server-paginated page — every paginated browse endpoint exposes
 *  `{ items, total, offset }` (map `shows`/… onto `items` in the caller). */
export interface PaginatedPage<TItem> {
  items: TItem[];
  total: number;
  offset: number;
}

/** Shared driver for the offset-paginated browse hooks: accumulates pages so
 *  "Load more" appends, and resets when `queryKey` changes. The append is
 *  guarded by the response's own offset so a stale page cannot land wrongly. */
export function usePaginatedQuery<TItem, TPage extends PaginatedPage<TItem> = PaginatedPage<TItem>>({
  queryKey,
  enabled,
  pageSize,
  queryFn,
}: {
  /** Fully identifies the page series — every param that changes the result set
   *  must be part of it; the offset is appended internally. */
  queryKey: QueryKey;
  enabled: boolean;
  pageSize: number;
  queryFn: (offset: number) => Promise<TPage>;
}) {
  const [offset, setOffset] = useState(0);
  const queryClient = useQueryClient();
  // Seed the accumulator from cached page 0 so a remount with a warm cache
  // skips the one-frame EMPTY grid; a genuinely empty series seeds `[]`. Stale
  // cache is fine — the merge effect refetches offset 0 and replaces the list.
  const [allItems, setAllItems] = useState<TItem[]>(() => {
    const cached = queryClient.getQueryData<TPage>([...queryKey, 0]);
    return cached && cached.offset === 0 ? cached.items : [];
  });

  const query = useQuery<TPage>({
    queryKey: [...queryKey, offset] as const,
    queryFn: async () => queryFn(offset),
    enabled,
    // Keep the previous page as `data` while the next fetches: TanStack Query v5
    // drops it when the offset key changes, flipping `hasMore` and unmounting the
    // grid to a skeleton (the jump-to-top on "Load more"). The merge below guards
    // on the response offset, so the placeholder is never merged.
    placeholderData: keepPreviousData,
  });

  // Reset the accumulator + offset when the page series changes. Compared by
  // value: callers build fresh key arrays every render, so a reference compare
  // would reset on every render and loop forever.
  const resetKey = JSON.stringify(queryKey);
  const prevKey = useRef<string>("");
  useEffect(() => {
    if (resetKey !== prevKey.current) {
      setAllItems([]);
      setOffset(0);
      prevKey.current = resetKey;
    }
  }, [resetKey]);

  // Merge a page response only when it answers the current offset. Page 0 always
  // replaces the list (its refetch is the freshest truth); a new page appends; a
  // refetch of an appended page replaces that slice in place.
  useEffect(() => {
    if (!query.data || query.data.offset !== offset) return;
    const page = query.data;
    setAllItems((prev) => {
      if (offset === 0 || prev.length === 0) return page.items;
      if (prev.length <= offset) return [...prev, ...page.items];
      const next = [...prev];
      next.splice(offset, page.items.length, ...page.items);
      return next;
    });
  }, [query.data, offset]);

  const hasMore = query.data ? query.data.offset + query.data.items.length < query.data.total : false;

  // Re-entrancy guard: two loadMore calls before `isFetching` flips would
  // advance the offset twice and permanently skip the middle page.
  const loadingRef = useRef(false);
  useEffect(() => {
    loadingRef.current = query.isFetching;
  }, [query.isFetching]);

  return {
    ...query,
    items: allItems,
    total: query.data?.total ?? 0,
    hasMore,
    loadMore: () => {
      if (!loadingRef.current && hasMore) {
        loadingRef.current = true;
        setOffset((prev) => prev + pageSize);
      }
    },
    // The raw latest-page response — callers with a richer page type read extras.
    page: query.data,
  };
}
