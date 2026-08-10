import { useEffect, useMemo, useRef, useState } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  getItem,
  mockItems,
  mockLibraries,
  mockProgress,
} from "@/lib/mock";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { homeKeys, itemKeys, libraryKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";
import type { MediaFilter, MediaType, SortMode } from "@/lib/constants";

/** Map frontend SortMode → API sort query param. */
const API_SORT = {
  recent: "added",
  title: "title",
  year: "year",
} as const satisfies Record<SortMode, "added" | "title" | "year">;

/** Page size for library grid pagination. */
const ITEMS_PER_PAGE = 20;

export function useItem(id: string) {
  return useQuery({
    queryKey: itemKeys.detail(id),
    queryFn: async () => getItem(id),
    initialData: getItem(id),
  });
}

/** Items of one library, server-sorted and paginated.
 *
 *  Accumulates pages in local state so "Load more" appends rather than
 *  replacing. Resets on library-id or sort changes. */
export function useItemsForLibrary(libraryId: string, sort: SortMode = "recent") {
  const [offset, setOffset] = useState(0);
  const [allItems, setAllItems] = useState<components["schemas"]["ItemResponse"][]>([]);

  const query = useQuery({
    queryKey: [...libraryKeys.items(libraryId, sort), offset] as const,
    queryFn: async () => {
      const page = assertOk(
        await client.libraries.items.get(libraryId, {
          sort: API_SORT[sort],
          limit: ITEMS_PER_PAGE,
          offset,
        }),
      );
      return page;
    },
    enabled: libraryId.length > 0,
  });

  // Reset item accumulator + offset when library or sort changes.
  const prevKey = useRef<string>("");
  const pageKey = `${libraryId}-${sort}`;
  useEffect(() => {
    if (pageKey !== prevKey.current) {
      setAllItems([]);
      setOffset(0);
      prevKey.current = pageKey;
    }
  }, [pageKey]);

  // Append new page items when the response offset matches the request.
  // The guard prevents double-appending when offset changes but the query
  // still holds the previous page's data (placeholderData).
  useEffect(() => {
    if (query.data && query.data.offset === offset) {
      const page = query.data;
      setAllItems((prev) => (offset === 0 ? page.items : [...prev, ...page.items]));
    }
  }, [query.data, offset]);

  const hasMore = query.data ? query.data.offset + query.data.items.length < query.data.total : false;
  const total = query.data?.total ?? 0;

  return {
    ...query,
    items: allItems,
    hasMore,
    total,
    loadMore: () => {
      if (!query.isFetching && hasMore) {
        setOffset((prev) => prev + ITEMS_PER_PAGE);
      }
    },
  };
}

function libraryIdForType(type: MediaType): string | undefined {
  return mockLibraries.find((lib) => lib.type === type)?.id;
}

export function useSearchResults(query: string, filter: MediaFilter) {
  // One computation shared by queryFn and initialData (and memoized so typing
  // in the search box doesn't re-filter on every keystroke render).
  const results = useMemo(() => searchItems(query, filter), [query, filter]);
  return useQuery({
    queryKey: itemKeys.search(query, filter),
    queryFn: async () => results,
    initialData: results,
  });
}

function searchItems(query: string, filter: MediaFilter) {
  const trimmed = query.trim().toLowerCase();
  const libraryId = filter === "all" ? undefined : libraryIdForType(filter);
  return mockItems.filter((item) => {
    const matchesQuery = trimmed === "" || (item.title ?? "").toLowerCase().includes(trimmed);
    const matchesFilter = libraryId === undefined || item.library_id === libraryId;
    return matchesQuery && matchesFilter;
  });
}

export function useFavorites() {
  return useQuery({
    queryKey: itemKeys.favorites,
    queryFn: async () => assertOk(await client.favorites.list.get({})).items,
  });
}

export function useContinueWatching() {
  return useQuery({
    queryKey: itemKeys.continueWatching,
    queryFn: async () => assertOk(await client.playback.continue_watching.get()),
  });
}

/**
 * Home "Recently added" row (MAR-101): real items from the first three
 * libraries via `?sort=added`, merged by recency. There is no global
 * "recently added" endpoint; per-library pages are the honest v1 source
 * (smart home-row ordering is MAR-054).
 */
export function useLatestAdditions() {
  return useQuery({
    queryKey: homeKeys.latestAdditions,
    queryFn: async () => {
      const libraries = assertOk(await client.libraries.list.get());
      const perLibrary = await Promise.all(
        libraries.slice(0, 3).map(async (library) => {
          const page = assertOk(
            await client.libraries.items.get(library.id, { sort: "added", limit: 8 }),
          );
          return page.items;
        }),
      );
      return perLibrary
        .flat()
        .sort((a, b) => (b.updated_at ?? 0) - (a.updated_at ?? 0))
        .slice(0, 20);
    },
  });
}

/** Watched-progress fraction per item id (grid progress bars). */
export function useProgressMap() {
  return useQuery({
    queryKey: itemKeys.progress,
    queryFn: async () => mockProgress,
    initialData: mockProgress,
  });
}

/** Shows for a TV library — paginated, server-sorted.
 *  Uses `GET /libraries/{id}/shows?sort=&limit=&offset=`. */
export function useShowsForLibrary(libraryId: string, sort: SortMode = "recent") {
  const [offset, setOffset] = useState(0);
  const [allItems, setAllItems] = useState<components["schemas"]["ShowResponse"][]>([]);

  const query = useQuery({
    queryKey: [...libraryKeys.items(libraryId, "shows-paginated"), sort, offset] as const,
    queryFn: async () => {
      const result = await client.libraries.shows.get(libraryId, {
        sort: API_SORT[sort], limit: ITEMS_PER_PAGE, offset,
      });
      return assertOk(result);
    },
    enabled: libraryId.length > 0,
  });

  // Reset on sort/library change.
  const prevKey = useRef<string>("");
  const pageKey = `${libraryId}-${sort}`;
  useEffect(() => {
    if (pageKey !== prevKey.current) {
      setAllItems([]);
      setOffset(0);
      prevKey.current = pageKey;
    }
  }, [pageKey]);

  // Accumulate pages.
  useEffect(() => {
    if (query.data && query.data.offset === offset) {
      const page = query.data.shows;
      setAllItems((prev) => (offset === 0 ? page : [...prev, ...page]));
    }
  }, [query.data, offset]);

  const hasMore = query.data ? query.data.offset + query.data.shows.length < query.data.total : false;

  return {
    entries: allItems,
    total: query.data?.total ?? 0,
    hasMore,
    loadMore: () => {
      if (!query.isFetching && hasMore) {
        setOffset((prev) => prev + ITEMS_PER_PAGE);
      }
    },
    isLoading: query.isLoading || query.isPlaceholderData,
    isError: query.isError,
    refetch: query.refetch,
    view: "shows" as const,
  };
}

/** Browse content for a library — routes to the right endpoint by type. */
export function useLibraryContent(libraryId: string, sort: SortMode) {
  const { data: library } = useQuery({
    queryKey: libraryKeys.detail(libraryId),
    queryFn: async () => assertOk(await client.libraries.getById.get(libraryId)),
    enabled: libraryId.length > 0,
  });
  const isShows = library?.type === "tv";

  // Don't fire either hook until we know the library type (prevents a
  // wasted items-query that gets cancelled when library resolves as TV).
  const resolvedId = library ? libraryId : "";
  const items = useItemsForLibrary(isShows ? "" : resolvedId, sort);
  const shows = useShowsForLibrary(isShows ? resolvedId : "", sort);

  if (!isShows) {
    return {
      entries: items.items,
      total: items.total,
      hasMore: items.hasMore,
      loadMore: items.loadMore,
      isLoading: items.isLoading || !library,
      isError: items.isError,
      refetch: items.refetch,
      view: "movies" as const,
    };
  }
  return {
    entries: shows.entries,
    total: shows.total,
    hasMore: shows.hasMore,
    loadMore: shows.loadMore,
    isLoading: shows.isLoading || !library,
    isError: shows.isError,
    refetch: shows.refetch,
    view: "shows" as const,
  };
}
