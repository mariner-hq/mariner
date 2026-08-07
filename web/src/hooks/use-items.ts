import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { getItem, itemsForLibrary, mockContinueWatching, mockItems, mockLibraries, mockProgress } from "@/lib/mock";
import { homeKeys, itemKeys, libraryKeys } from "@/lib/query-keys";
import type { SortMode } from "@/lib/constants";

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

function libraryIdForType(type: "movie" | "tv" | "music"): string | undefined {
  return mockLibraries.find((lib) => lib.type === type)?.id;
}

export function useSearchResults(query: string, filter: "all" | "movie" | "tv" | "music") {
  // One computation shared by queryFn and initialData (and memoized so typing
  // in the search box doesn't re-filter on every keystroke render).
  const results = useMemo(() => searchItems(query, filter), [query, filter]);
  return useQuery({
    queryKey: itemKeys.search(query, filter),
    queryFn: async () => results,
    initialData: results,
  });
}

function searchItems(query: string, filter: "all" | "movie" | "tv" | "music") {
  const trimmed = query.trim().toLowerCase();
  const libraryId = filter === "all" ? undefined : libraryIdForType(filter);
  return mockItems.filter((item) => {
    const matchesQuery = trimmed === "" || (item.title ?? "").toLowerCase().includes(trimmed);
    const matchesFilter = libraryId === undefined || item.library_id === libraryId;
    return matchesQuery && matchesFilter;
  });
}

export function useFavorites() {
  const favorites = useMemo(() => mockItems.filter((entry) => entry.favorited), []);
  return useQuery({
    queryKey: itemKeys.favorites,
    queryFn: async () => favorites,
    initialData: favorites,
  });
}

export function useContinueWatching() {
  return useQuery({
    queryKey: itemKeys.continueWatching,
    queryFn: async () => mockContinueWatching,
    initialData: mockContinueWatching,
  });
}

/** Home rows: the full fixture set as "latest additions". */
export function useLatestAdditions() {
  return useQuery({
    queryKey: homeKeys.latestAdditions,
    queryFn: async () => mockItems,
    initialData: mockItems,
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
