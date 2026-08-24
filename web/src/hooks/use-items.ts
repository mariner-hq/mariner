import { useMemo } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { homeKeys, itemKeys, libraryKeys, showKeys, genreKeys } from "@/lib/query-keys";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { entryId, isMediaEntry, isTvEntry, type LibraryItemResponse, type MediaItemEntry } from "@/lib/library-item";
import type { components } from "@/types/api";
import type { SortMode } from "@/lib/constants";

type ItemResponse = components["schemas"]["ItemResponse"];

/** Map frontend SortMode → API sort query param. */
const API_SORT = {
  recent: "added",
  title: "title",
  year: "year",
} as const satisfies Record<SortMode, "added" | "title" | "year">;

/** Page size for library grid pagination. */
const ITEMS_PER_PAGE = 20;

/** "More like this" row size. The genre fetch is larger than the cap so
 *  same-kind filtering (movies exclude tracks) still fills the row. */
const RELATED_MAX = 20;
const RELATED_GENRE_FETCH = 24;

export function useItem(id: string) {
  return useQuery({
    queryKey: itemKeys.detail(id),
    queryFn: async () => assertOk(await client.items.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** A show with its seasons. */
export function useShow(id: string) {
  return useQuery({
    queryKey: showKeys.detail(id),
    queryFn: async () => assertOk(await client.shows.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** A season with its parent show. */
export function useSeason(id: string) {
  return useQuery({
    queryKey: showKeys.seasonDetail(id),
    queryFn: async () => assertOk(await client.shows.seasons.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** Episodes of one season — the season page's episode grid. */
export function useSeasonItems(seasonId: string, limit = 100) {
  return useQuery({
    queryKey: showKeys.seasonItems(seasonId),
    queryFn: async () => assertOk(await client.shows.seasons.items.get(seasonId, { limit })),
    enabled: seasonId.length > 0,
  });
}

/** Probed technical data (container, codecs, resolution, duration) — the
 *  detail page's "Technical details" block. `summary` is null until the server
 *  has probed the file, so the block hides until data exists. */
export function useTechnicalInfo(id: string) {
  return useQuery({
    queryKey: itemKeys.technicalInfo(id),
    queryFn: async () => assertOk(await client.items.technical_info.get(id)),
    enabled: id.length > 0,
    // Probing runs server-side on first request; don't refetch aggressively.
    staleTime: 5 * 60 * 1000,
  });
}

/** "More like this" for shows/episodes — episodes recommend shows, never
 *  episodes. */
export function useRelatedShows(libraryId: string, excludeId: string) {
  const query = useQuery({
    queryKey: showKeys.related(libraryId),
    // Fetch one past the row cap so excluding the current show still fills
    // the row (the server slices, so the library's whole show list is never
    // transferred for a 20-item "more like this" row).
    queryFn: async () =>
      assertOk(await client.shows.list.get({ library_id: libraryId, limit: RELATED_MAX + 1 })),
    enabled: libraryId.length > 0,
  });
  const related = (query.data ?? []).filter((entry) => entry.id !== excludeId).slice(0, RELATED_MAX);
  return { ...query, related };
}

/** "More like this" for media items — type-aware and never mixed: movies
 *  recommend movies, music recommends music. Returns an empty list when the
 *  item has no genres (the row simply doesn't render). Genre hits can now be
 *  shows (TV entries), so shows are excluded here — they recommend via
 *  `useRelatedShows`. */
export function useRelatedItems(item: ItemResponse | undefined) {
  const isEpisode = item?.season_id != null;
  // Music albums are tracks; everything else is a movie. Genre hits are the
  // tagged entries, so the same-kind filter switches on `kind`.
  const isMusic = item?.album_id != null;
  const genreId = item?.genres[0]?.id ?? "";
  const query = useQuery({
    queryKey: genreKeys.items(genreId, RELATED_GENRE_FETCH),
    queryFn: async () => assertOk(await client.genres.items.get(genreId, { limit: RELATED_GENRE_FETCH })),
    enabled: genreId.length > 0 && !isEpisode,
  });
  const sameKind = (entry: MediaItemEntry) => (isMusic ? entry.kind === "music" : entry.kind === "movie");
  const related = (query.data?.items ?? [])
    .filter(isMediaEntry)
    .filter(sameKind)
    .filter((entry) => entry.item.id !== item?.id)
    .slice(0, RELATED_MAX);
  return { ...query, related };
}

export function useToggleFavorite(itemId: string) {
  const queryClient = useQueryClient();

  return useMutation({
    mutationFn: async ({ favorited }: { favorited: boolean }) => {
      if (favorited) {
        await client.favorites.deleteById.delete(itemId);
      } else {
        await client.favorites.update.put(itemId);
      }
    },
    onMutate: async ({ favorited }) => {
      // Cancel an in-flight detail query so it can't overwrite the optimistic value.
      await queryClient.cancelQueries({ queryKey: itemKeys.detail(itemId) });

      // Snapshot the previous value for rollback on failure.
      const previous = queryClient.getQueryData<ItemResponse>(itemKeys.detail(itemId));

      queryClient.setQueryData<ItemResponse>(itemKeys.detail(itemId), (old) => {
        if (!old) return old;
        return { ...old, favorited: !favorited };
      });

      return { previous };
    },
    onError: (_err, _vars, context) => {
      if (context?.previous) {
        queryClient.setQueryData(itemKeys.detail(itemId), context.previous);
      }
    },
    onSettled: () => {
      // Refetch ground truth; also refreshes the favorites list if it is open.
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(itemId) });
      void queryClient.invalidateQueries({ queryKey: itemKeys.favorites });
    },
  });
}

/** Items of one library, server-sorted and paginated. The server returns the
 *  tagged `LibraryItemResponse` entries (kind-aware by library type), so a TV
 *  library yields `kind:"tv"` shows and a movie/library yields `kind:"movie"`/
 *  `kind:"music"` items.
 *
 *  Accumulates pages in local state so "Load more" appends rather than
 *  replacing. Resets on library-id or sort changes. */
export function useItemsForLibrary(libraryId: string, sort: SortMode = "recent") {
  return usePaginatedQuery<LibraryItemResponse>({
    queryKey: libraryKeys.items(libraryId, sort),
    enabled: libraryId.length > 0,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(
        await client.libraries.items.get(libraryId, {
          sort: API_SORT[sort],
          limit: ITEMS_PER_PAGE,
          offset,
        }),
      );
      return { items: page.items, total: page.total, offset: page.offset };
    },
  });
}

/** One search page response — items (paginated) plus the capped people list. */
type SearchPage = components["schemas"]["SearchResponse"];

/** Search the library — real API, debounced by the page, disabled while the
 *  query is empty. One request per query: the response carries every media
 *  type plus people, and the page's tabs filter that list client-side, so
 *  switching tabs never refetches. TV results are show entries. */
export function useSearchResults(query: string) {
  const trimmed = query.trim();

  const result = usePaginatedQuery<LibraryItemResponse, SearchPage>({
    queryKey: itemKeys.search(trimmed),
    enabled: trimmed.length > 0,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const data = assertOk(
        await client.search.list.get({ q: trimmed, limit: ITEMS_PER_PAGE, offset }),
      );
      return data;
    },
  });

  return { ...result, people: result.page?.people ?? [] };
}

/** The user's favorited items — server-paginated with local offset
 *  accumulation ("Load more" appends), same driver as the other grids. The
 *  favorites endpoint returns flat playable items, not tagged entries. */
export function useFavorites() {
  return usePaginatedQuery<ItemResponse>({
    queryKey: itemKeys.favorites,
    enabled: true,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(await client.favorites.list.get({ limit: ITEMS_PER_PAGE, offset }));
      return page;
    },
  });
}

export function useContinueWatching() {
  return useQuery({
    queryKey: itemKeys.continueWatching,
    queryFn: async () => assertOk(await client.playback.continue_watching.get()),
  });
}

/**
 * Home "Recently added" row: there is no global "recently added" endpoint —
 * per-library pages are the honest v1 source. Returns the tagged entries
 * (kind-aware by library type) so the home rows can render either playable
 * items or shows.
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
        .sort((a, b) => (updatedAt(b) ?? 0) - (updatedAt(a) ?? 0))
        .slice(0, 20);
    },
  });
}

/** The entry's last-updated timestamp for sorting "Recently added" — read
 *  from the unwrapped playable item (movie/music) or the show (TV). */
function updatedAt(entry: LibraryItemResponse): number | null {
  return isTvEntry(entry) ? entry.show.updated_at : entry.item.updated_at;
}

/** Watched-progress fraction per item id, derived from the cached
 *  continue-watching response (its items carry `position_seconds` /
 *  `duration_seconds`). Reads through `useQueryCacheData` because useQuery
 *  observers don't re-render on other keys' cache updates in this stack. */
export function useProgressMap(): Record<string, number> {
  const continueWatching = useQueryCacheData<components["schemas"]["ItemResponse"][]>(
    itemKeys.continueWatching,
  );
  // Memoized on the cached array reference: the map is a derived value, and
  // a fresh object every render would churn HomePage → MediaRow props.
  return useMemo(() => {
    const map: Record<string, number> = {};
    for (const item of continueWatching ?? []) {
      const pos = item.position_seconds;
      const dur = item.duration_seconds;
      if (typeof pos === "number" && typeof dur === "number" && dur > 0) {
        map[item.id] = Math.min(pos / dur, 1);
      }
    }
    return map;
  }, [continueWatching]);
}

/** The continue-watching row for one item — its raw resume position and
 *  duration, from the continue-watching cache. The item page's Resume button
 *  hands this to the player as a launch hint, so opening the player from the
 *  detail page resumes reliably (the same guarantee the home row has). */
export function useResumeRow(itemId: string) {
  const continueWatching = useQueryCacheData<components["schemas"]["ItemResponse"][]>(
    itemKeys.continueWatching,
  );
  return useMemo(() => {
    const row = continueWatching?.find((item) => item.id === itemId);
    if (!row) return null;
    const pos = row.position_seconds;
    if (typeof pos !== "number" || pos <= 0) return null;
    return {
      positionSeconds: pos,
      durationSeconds: typeof row.duration_seconds === "number" ? row.duration_seconds : 0,
    };
  }, [continueWatching, itemId]);
}

/** Browse content for a library — the backend is type-aware by library type:
 *  a TV library returns `kind:"tv"` entries, a movie/music library returns
 *  playable entries, so this single hook serves every library kind. */
export function useLibraryContent(libraryId: string, sort: SortMode) {
  const { data: library } = useQuery({
    queryKey: libraryKeys.detail(libraryId),
    queryFn: async () => assertOk(await client.libraries.getById.get(libraryId)),
    enabled: libraryId.length > 0,
  });

  // Don't fire the items query until we know the library exists (prevents a
  // wasted items-query that gets cancelled when the library resolves).
  const resolvedId = library ? libraryId : "";
  const items = useItemsForLibrary(resolvedId, sort);

  return {
    entries: items.items,
    total: items.total,
    hasMore: items.hasMore,
    loadMore: items.loadMore,
    isLoading: items.isLoading || !library,
    isError: items.isError,
    refetch: items.refetch,
    view: "items" as const,
  };
}

/** Entry id for navigation — show id for shows, item id otherwise. */
export { entryId };

/** Shows for a TV library — paginated, server-sorted.
 *  Uses `GET /libraries/{id}/shows?sort=&limit=&offset=`. The shows endpoint
 *  returns plain show summaries; `episode_count` is no longer on
 *  `ShowResponse`, so any count is derived at the call site. */
export function useShowsForLibrary(libraryId: string, sort: SortMode = "recent") {
  const query = usePaginatedQuery<components["schemas"]["ShowResponse"]>({
    queryKey: libraryKeys.shows(libraryId, sort),
    enabled: libraryId.length > 0,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(
        await client.libraries.shows.get(libraryId, {
          sort: API_SORT[sort],
          limit: ITEMS_PER_PAGE,
          offset,
        }),
      );
      return { items: page.shows, total: page.total, offset: page.offset };
    },
  });

  return {
    entries: query.items,
    total: query.total,
    hasMore: query.hasMore,
    loadMore: query.loadMore,
    isLoading: query.isLoading || query.isPlaceholderData,
    isError: query.isError,
    refetch: query.refetch,
    view: "shows" as const,
  };
}
