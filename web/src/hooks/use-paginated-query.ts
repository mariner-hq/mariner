import { useEffect, useRef, useState } from "react";
import { keepPreviousData, useQuery, useQueryClient, type QueryKey } from "@tanstack/react-query";

/** One server-paginated page — every paginated browse endpoint exposes
 *  `{ items, total, offset }` (map `shows`/… onto `items` in the caller). */
export interface PaginatedPage<TItem> {
  items: TItem[];
  total: number;
  offset: number;
}

/** Shared driver for the offset-paginated browse hooks (library grid, show
 *  grid, genre items). Accumulates pages in local state so "Load more"
 *  appends rather than replaces; resets the accumulator when `queryKey`
 *  changes (library/sort/genre); exposes `hasMore`/`loadMore`.
 *
 *  The append is guarded by the response's own offset so a stale page can
 *  never land on the wrong accumulator position. */
export function usePaginatedQuery<TItem, TPage extends PaginatedPage<TItem> = PaginatedPage<TItem>>({
  queryKey,
  enabled,
  pageSize,
  queryFn,
}: {
  /** Fully identifies the page series — every param that changes the result
   *  set (library id, sort, genre id) must be part of it. The offset is
   *  appended internally. */
  queryKey: QueryKey;
  enabled: boolean;
  pageSize: number;
  queryFn: (offset: number) => Promise<TPage>;
}) {
  const [offset, setOffset] = useState(0);
  const queryClient = useQueryClient();
  // Seed the accumulator from the cached page-0 response so a remount with a
  // warm cache skips the one-frame EMPTY grid (Issue 11): the merge effect
  // below would otherwise fill the accumulator a frame after first paint,
  // while the page's loading gate (keyed on the query status) already
  // resolved instantly from cache. A genuinely empty series seeds `[]` — the
  // page's empty state still renders. Stale cache is fine: the refetch lands
  // via the merge effect (offset 0 replaces the whole list).
  const [allItems, setAllItems] = useState<TItem[]>(() => {
    const cached = queryClient.getQueryData<TPage>([...queryKey, 0]);
    return cached && cached.offset === 0 ? cached.items : [];
  });

  const query = useQuery<TPage>({
    queryKey: [...queryKey, offset] as const,
    queryFn: async () => queryFn(offset),
    enabled,
    // Keep the previous page's response as `data` while the next page
    // fetches. Without this, TanStack Query v5 drops `data` the moment the
    // offset key changes: `hasMore` flips false and `isPending`/`isLoading`
    // flip true during a load-more fetch, so every page unmounts its grid
    // for a skeleton — the page collapses and the browser clamps the scroll
    // position (the jump-to-top on "Load more"). The merge effect below
    // already guards on `data.offset === offset`, so the placeholder (old
    // page) is never merged into the accumulator.
    placeholderData: keepPreviousData,
  });

  // Reset the accumulator + offset when the page series changes. Compared by
  // value: callers build fresh key arrays every render (`keys.items(id)`),
  // so a reference comparison would reset on every render and loop forever.
  const resetKey = JSON.stringify(queryKey);
  const prevKey = useRef<string>("");
  useEffect(() => {
    if (resetKey !== prevKey.current) {
      setAllItems([]);
      setOffset(0);
      prevKey.current = resetKey;
    }
  }, [resetKey]);

  // Merge a page response into the accumulator, but only when it answers the
  // current request (a stale response for a previous offset is ignored).
  // Page 0 always replaces the whole list — its refetch is the freshest
  // truth (e.g. an item added to a collection elsewhere). A never-appended
  // page appends; a refetch of an already-appended page replaces that page's
  // slice in place, so new content lands without duplicating the old page.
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

  // A re-entrancy guard for loadMore: two invocations before the fetch flips
  // `isFetching` would advance the offset twice and permanently skip the
  // middle page (the accumulator merge trusts the response offset).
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
    // The raw latest-page response — callers with a richer page type (e.g.
    // search's people section) read their extras from it.
    page: query.data,
  };
}
