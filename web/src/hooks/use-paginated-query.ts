import { useMemo } from "react";
import { useInfiniteQuery, type QueryKey } from "@tanstack/react-query";

type PaginatedPage<T> = {
  items: T[];
  offset: number;
  next_cursor?: string | null;
} & ({ total: number } | { has_more: boolean });

interface Boundary {
  offset: number;
  cursor?: string;
}

function nextBoundary<T>(
  last: PaginatedPage<T>,
  _: PaginatedPage<T>[],
  current: Boundary,
  history: Boundary[],
): Boundary | undefined {
  // Count server rows independently of deduplication and client-side filtering.
  const offset = current.offset + last.items.length;
  if (!last.items.length) return undefined;
  // A fresh cursor proves there is a successor, even when overlapping rows
  // under concurrent edits make the raw offset reach the old count early.
  const cursor = last.next_cursor;
  if (cursor && !history.some((boundary) => boundary.cursor === cursor)) {
    return { offset, cursor };
  }
  const more = "has_more" in last ? last.has_more : offset < last.total;
  return more ? { offset } : undefined;
}

/** Cache the whole series under its viewer-scoped query key. A refetch replaces
 * pages atomically and recomputes boundaries from the new responses. */
export function usePaginatedQuery<T, P extends PaginatedPage<T> = PaginatedPage<T>>({
  queryKey,
  enabled,
  queryFn,
  identity,
  visible,
}: {
  queryKey: QueryKey;
  enabled: boolean;
  queryFn: (offset: number, cursor: string | undefined, signal: AbortSignal) => Promise<P>;
  identity: (item: T) => string;
  visible?: (item: T) => boolean;
}) {
  const query = useInfiniteQuery({
    queryKey,
    enabled,
    initialPageParam: { offset: 0 } satisfies Boundary,
    queryFn: async ({ pageParam, signal }: { pageParam: Boundary; signal: AbortSignal }) => {
      const { offset, cursor } = pageParam;
      const request = offset ? AbortSignal.any([signal, AbortSignal.timeout(10_000)]) : signal;
      const page = await queryFn(offset, cursor, request);
      request.throwIfAborted();
      if (!cursor && page.offset !== offset) throw new Error("Unexpected pagination offset");
      return page;
    },
    getNextPageParam: nextBoundary<T>,
    retry: false,
    // Let an offline append fail into the manual footer instead of queueing an
    // automatic retry for reconnect while the user is looking at the list.
    networkMode: "always",
    refetchOnReconnect: false,
    refetchOnWindowFocus: false,
    staleTime: 60_000,
  });
  const pages = query.data?.pages;
  const page = pages?.at(-1);
  const { items, stalled } = useMemo(() => {
    const seen = new Set<string>();
    const items: T[] = [];
    let unchanged = 0;
    let visibleCount = 0;
    for (const batch of pages ?? []) {
      const before = visibleCount;
      for (const item of batch.items) {
        const key = identity(item);
        if (seen.has(key)) continue;
        seen.add(key);
        items.push(item);
        if (!visible || visible(item)) visibleCount++;
      }
      unchanged = before === visibleCount ? unchanged + 1 : 0;
    }
    return { items, stalled: unchanged >= 2 };
  }, [pages, identity, visible]);

  return {
    ...query,
    data: page,
    page,
    items,
    total: page && "total" in page ? page.total : items.length,
    isError: query.isError && !page,
    hasMore: query.hasNextPage,
    recovery: query.isFetchNextPageError || stalled,
    loadMore: () => {
      if (query.hasNextPage && !query.isFetching) {
        void query.fetchNextPage({ cancelRefetch: false });
      }
    },
  };
}
