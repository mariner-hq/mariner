import { useEffect, useRef, useState } from "react";
import { useQuery, type QueryKey } from "@tanstack/react-query";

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
export function usePaginatedQuery<TItem>({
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
  queryFn: (offset: number) => Promise<PaginatedPage<TItem>>;
}) {
  const [offset, setOffset] = useState(0);
  const [allItems, setAllItems] = useState<TItem[]>([]);

  const query = useQuery({
    queryKey: [...queryKey, offset] as const,
    queryFn: async () => queryFn(offset),
    enabled,
  });

  // Reset the accumulator + offset when the page series changes.
  const resetKey = JSON.stringify(queryKey);
  const prevKey = useRef<string>("");
  useEffect(() => {
    if (resetKey !== prevKey.current) {
      setAllItems([]);
      setOffset(0);
      prevKey.current = resetKey;
    }
  }, [resetKey]);

  // Append new page items when the response offset matches the request. The
  // guard prevents double-appending when the offset changed but the query
  // still holds the previous page's data.
  useEffect(() => {
    if (query.data && query.data.offset === offset) {
      const page = query.data;
      setAllItems((prev) => (offset === 0 ? page.items : [...prev, ...page.items]));
    }
  }, [query.data, offset]);

  const hasMore = query.data ? query.data.offset + query.data.items.length < query.data.total : false;

  return {
    ...query,
    items: allItems,
    total: query.data?.total ?? 0,
    hasMore,
    loadMore: () => {
      if (!query.isFetching && hasMore) {
        setOffset((prev) => prev + pageSize);
      }
    },
  };
}
