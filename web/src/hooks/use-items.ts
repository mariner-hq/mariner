import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import {
  getItem,
  itemsForLibrary,
  mockItems,
  mockLibraries,
  mockProgress,
} from "@/lib/mock";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { homeKeys, itemKeys, libraryKeys } from "@/lib/query-keys";
import type { MediaFilter, MediaType, SortMode } from "@/lib/constants";

function bySort(sort: SortMode) {
  return (a: (typeof mockItems)[number], b: (typeof mockItems)[number]) => {
    if (sort === "title") return (a.title ?? "").localeCompare(b.title ?? "");
    if (sort === "year") return (b.year ?? 0) - (a.year ?? 0);
    return (b.updated_at ?? 0) - (a.updated_at ?? 0);
  };
}

export function useItem(id: string) {
  return useQuery({
    queryKey: itemKeys.detail(id),
    queryFn: async () => getItem(id),
    initialData: getItem(id),
  });
}

/** Items of one library, sorted per the URL sort mode (server-side at swap). */
export function useItemsForLibrary(libraryId: string, sort: SortMode = "recent") {
  // Shared by queryFn and initialData and memoized so grid re-renders don't
  // re-sort on every pass (trivial at fixture scale, wasteful at real scale).
  const items = useMemo(() => itemsForLibrary(libraryId).sort(bySort(sort)), [libraryId, sort]);
  return useQuery({
    queryKey: libraryKeys.items(libraryId, sort),
    queryFn: async () => items,
    initialData: items,
  });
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
