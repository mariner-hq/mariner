import { useQuery } from "@tanstack/react-query";
import { getItem, itemsForLibrary, mockContinueWatching, mockItems, mockLibraries, mockProgress } from "@/lib/mock";
import { itemKeys, libraryKeys } from "@/lib/query-keys";

/** Sort modes for the library grid — URL-persistent via validateSearch. */
export type SortMode = "recent" | "title" | "year";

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
  return useQuery({
    queryKey: libraryKeys.items(libraryId, sort),
    queryFn: async () => itemsForLibrary(libraryId).sort(bySort(sort)),
    initialData: itemsForLibrary(libraryId).sort(bySort(sort)),
  });
}

function libraryIdForType(type: "movie" | "tv" | "music"): string | undefined {
  return mockLibraries.find((lib) => lib.type === type)?.id;
}

export function useSearchResults(query: string, filter: "all" | "movie" | "tv" | "music") {
  return useQuery({
    queryKey: itemKeys.search(query, filter),
    queryFn: async () => searchItems(query, filter),
    initialData: searchItems(query, filter),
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
  return useQuery({
    queryKey: itemKeys.favorites,
    queryFn: async () => mockItems.filter((entry) => entry.favorited),
    initialData: mockItems.filter((entry) => entry.favorited),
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
    queryKey: itemKeys.detail("__latest"),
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
