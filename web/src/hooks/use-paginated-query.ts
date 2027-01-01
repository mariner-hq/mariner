import { useMemo } from "react";
import { useInfiniteQuery, type QueryKey } from "@tanstack/react-query";
import { listingKey } from "@/lib/query-keys";

export function rowId(row: { id: string }) {
  return row.id;
}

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

/** Reuse the deduplication index only when TanStack preserves the whole prefix.
 * A changed page, a shorter series or a new visibility predicate rebuilds it. */
function createProjection<T>(identity: (item: T) => string, visible?: (item: T) => boolean) {
  let previous: PaginatedPage<T>[] = [];
  let seen = new Set<string>();
  let items: T[] = [];
  let groups: { offset: number; items: T[] }[] = [];
  let unchanged = 0;
  return (pages: PaginatedPage<T>[]) => {
    if (!previous.every((batch, index) => batch === pages[index])) {
      previous = [];
      seen = new Set();
      items = [];
      groups = [];
      unchanged = 0;
    }
    const added: T[] = [];
    const batches = pages.slice(previous.length);
    if (batches.length) groups = groups.slice();
    for (const batch of batches) {
      const start = added.length;
      let grew = false;
      for (const item of batch.items) {
        const key = identity(item);
        if (seen.has(key)) continue;
        seen.add(key);
        added.push(item);
        if (!visible || visible(item)) grew = true;
      }
      unchanged = grew ? 0 : unchanged + 1;
      groups.push({ offset: batch.offset, items: added.slice(start) });
    }
    previous = pages;
    if (added.length) items = items.concat(added);
    return { items, groups, stalled: unchanged >= 2 };
  };
}

/** Cache the whole series under its viewer-scoped query key. A refetch replaces
 * pages atomically and recomputes boundaries from the new responses. */
export function usePaginatedQuery<T, P extends PaginatedPage<T> = PaginatedPage<T>>({
  queryKey,
  visit,
  enabled,
  queryFn,
  identity,
  visible,
  hasSupplementaryResults,
}: {
  queryKey: QueryKey;
  visit?: string;
  enabled: boolean;
  queryFn: (offset: number, cursor: string | undefined, signal: AbortSignal) => Promise<P>;
  identity: (item: T) => string;
  visible?: (item: T) => boolean;
  /** Some feeds also carry visible data outside the paged item array. */
  hasSupplementaryResults?: (page: P) => boolean;
}) {
  const query = useInfiniteQuery({
    queryKey: listingKey(queryKey, visit),
    enabled,
    initialPageParam: { offset: 0 } satisfies Boundary,
    queryFn: async ({ pageParam, signal }: { pageParam: Boundary; signal: AbortSignal }) => {
      const { offset, cursor } = pageParam;
      const request = AbortSignal.any([signal, AbortSignal.timeout(10_000)]);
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
  const project = useMemo(() => createProjection(identity, visible), [identity, visible]);
  const { items, groups, stalled } = useMemo(() => project(pages ?? []), [pages, project]);
  const hasContent = items.length > 0 || Boolean(page && hasSupplementaryResults?.(page));
  const refreshFailed = query.isRefetchError && hasContent;

  return {
    ...query,
    data: page,
    page,
    groups,
    items,
    total: page && "total" in page ? page.total : items.length,
    isError: query.isError && !hasContent,
    hasMore: query.hasNextPage,
    showFooter: query.hasNextPage || refreshFailed,
    recovery: refreshFailed ? "refresh" as const : query.isFetchNextPageError || stalled,
    loadMore: () => {
      if (query.isFetching) return;
      if (refreshFailed) {
        void query.refetch({ cancelRefetch: false });
      } else if (query.hasNextPage) {
        void query.fetchNextPage({ cancelRefetch: false });
      }
    },
  };
}
