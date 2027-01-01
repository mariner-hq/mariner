import { useEffect, useMemo, useRef } from "react";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertSuccess, assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { browseKeys, homeKeys, itemKeys, showKeys, genreKeys } from "@/lib/query-keys";
import { useSseEvents } from "@/hooks/use-event-source";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { entryId, isMediaEntry, type LibraryItemResponse, type MediaItemEntry } from "@/lib/library-item";
import type { components } from "@/types/api";

type ItemResponse = components["schemas"]["ItemResponse"];

const ITEMS_PER_PAGE = 20;

/** Genre fetch is larger than the row cap so same-kind filtering still fills it. */
const RELATED_MAX = 20;
const RELATED_GENRE_FETCH = 24;

export function useItem(id: string) {
  return useQuery({
    queryKey: itemKeys.detail(id),
    queryFn: async () => assertOk(await client.items.getById.get(id)),
    enabled: id.length > 0,
  });
}

export function useShow(id: string) {
  return useQuery({
    queryKey: showKeys.detail(id),
    queryFn: async () => assertOk(await client.shows.getById.get(id)),
    enabled: id.length > 0,
  });
}

export function useSeason(id: string, options: { enabled?: boolean; refetchOnWindowFocus?: boolean } = {}) {
  return useQuery({
    queryKey: showKeys.seasonDetail(id),
    queryFn: async () => assertOk(await client.shows.seasons.getById.get(id)),
    ...options,
    enabled: id.length > 0 && options.enabled !== false,
  });
}

export function useSeasonItems(seasonId: string, limit = 100) {
  return useQuery({
    queryKey: showKeys.seasonItems(seasonId),
    queryFn: async () => assertOk(await client.shows.seasons.items.get(seasonId, { limit })),
    enabled: seasonId.length > 0,
  });
}

/** Probe verdict polling: refetch every 2s for at most a minute while pending;
 *  a probe that never resolves must not spin forever. */
const PROBE_POLL_SECONDS = 2_000;
export const PROBE_POLL_WINDOW_MS = 60_000;

/** Next refetch delay for a pending verdict; `null` once the window is spent. */
export function nextProbePoll(
  startedAt: number | null,
  now: number,
): { startedAt: number; delay: number | null } {
  const start = startedAt ?? now;
  return {
    startedAt: start,
    delay: now - start >= PROBE_POLL_WINDOW_MS ? null : PROBE_POLL_SECONDS,
  };
}

/** `summary` is absent until the verdict is `ok`; `probe_state` separates
 *  probing from unprobeable. */
export function useTechnicalInfo(
  id: string,
  options: { pollWhilePending?: boolean } = {},
) {
  const pollWhilePending = options.pollWhilePending ?? false;
  const pollStartedAt = useRef<number | null>(null);
  useEffect(() => {
    pollStartedAt.current = null;
  }, [id]);
  return useQuery({
    queryKey: itemKeys.technicalInfo(id),
    queryFn: async () => assertOk(await client.items.technical_info.get(id)),
    enabled: id.length > 0,
    // Probing runs server-side on first request; don't refetch aggressively.
    staleTime: 5 * 60 * 1000,
    refetchInterval: (query) => {
      if (!pollWhilePending || query.state.data?.probe_state !== "pending") {
        pollStartedAt.current = null;
        return false;
      }
      const next = nextProbePoll(pollStartedAt.current, Date.now());
      pollStartedAt.current = next.startedAt;
      return next.delay ?? false;
    },
  });
}

/** Episodes recommend shows, never episodes. */
export function useRelatedShows(
  showId: string,
  profile: components["schemas"]["ProfileResponse"] | undefined,
) {
  const query = useQuery({
    queryKey: showKeys.related(showId, profile?.id ?? "", profile?.max_content_rating),
    queryFn: async () => assertOk(await client.shows.related.get(showId)),
    enabled: !!profile && !!showId,
  });
  const related = (query.isEnabled && !query.isError ? query.data ?? [] : [])
    .filter((entry) => entry.id !== showId).slice(0, RELATED_MAX);
  return { ...query, related };
}

/** Movies use the server's ordered rail even without genres. Tracks retain
 * their genre shelf; episodes recommend via `useRelatedShows`. */
export function useRelatedItems(
  item: ItemResponse | undefined,
  libraryType: string | undefined,
  profile: components["schemas"]["ProfileResponse"] | undefined,
) {
  const isMusic = libraryType === "music";
  const id = item?.id ?? "";
  const genreId = item?.genres[0]?.id ?? "";
  const query = useQuery({
    queryKey: isMusic
      ? [...genreKeys.items(genreId, RELATED_GENRE_FETCH), 0]
      : browseKeys.related(id, profile?.id ?? "", profile?.max_content_rating),
    queryFn: async () => isMusic
      ? assertOk(await client.genres.items.get(genreId, { limit: RELATED_GENRE_FETCH }))
      : assertOk(await client.items.related.get(id)),
    enabled: !!profile && !!id && item?.season_id == null &&
      (isMusic ? !!genreId : libraryType === "movie"),
  });
  const sameKind = (entry: MediaItemEntry) => (isMusic ? entry.kind === "music" : entry.kind === "movie");
  const related = (query.isEnabled && !query.isError ? query.data?.items ?? [] : [])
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
        assertSuccess(await client.favorites.deleteById.delete(itemId));
      } else {
        assertSuccess(await client.favorites.update.put(itemId));
      }
    },
    onMutate: async ({ favorited }) => {
      // Cancel an in-flight detail query so it can't overwrite the optimistic value.
      await queryClient.cancelQueries({ queryKey: itemKeys.detail(itemId) });

      const previous = queryClient.getQueryData<ItemResponse>(itemKeys.detail(itemId));

      const optimistic = queryClient.setQueryData<ItemResponse>(itemKeys.detail(itemId), (old) => {
        if (!old) return old;
        return { ...old, favorited: !favorited };
      });

      return { previous, optimistic };
    },
    onError: (_err, _vars, context) => {
      // An account change or a newer detail fetch supersedes this snapshot.
      if (context?.previous && queryClient.getQueryData(itemKeys.detail(itemId)) === context.optimistic) {
        queryClient.setQueryData(itemKeys.detail(itemId), context.previous);
      }
    },
    onSettled: () => {
      // Refetch ground truth; also refresh the favorites listing and the home
      // feed, whose slides/cards carry `favorited`.
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(itemId) });
      void queryClient.invalidateQueries({ queryKey: browseKeys.favoritesScope() });
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
    },
  });
}

type SearchPage = components["schemas"]["SearchResponse"];

/** One request per query; the page's tabs filter the response client-side, so
 *  switching tabs never refetches. TV results are show entries. */
export function useSearchResults(query: string, visible?: (item: LibraryItemResponse) => boolean, visit?: string) {
  const trimmed = query.trim();

  const result = usePaginatedQuery<LibraryItemResponse, SearchPage>({
    visit,
    queryKey: itemKeys.search(trimmed),
    hasSupplementaryResults: (page) => page.people.length > 0,
    visible,
    enabled: trimmed.length > 0,
    identity: entryId,
    queryFn: async (offset, _cursor, signal) => {
      const data = assertOk(
        await client.search.list.get({ q: trimmed, limit: ITEMS_PER_PAGE, offset }, { signal }),
      );
      return data;
    },
  });

  return { ...result, people: result.page?.people ?? [], suggestion: result.page?.suggestion ?? null };
}

/**
 * The home feed: one request for every home section (featured, continue-watching,
 * favorites, per-library recently added); the server enforces the artwork rules.
 * Continue-watching rows are mirrored into their shared cache key so progress
 * bars elsewhere need no second request.
 */
export function useHomeFeed() {
  const queryClient = useQueryClient();
  useSseEvents(
    ["scan.completed", "scan.cancelled", "library.scanned", "enrichment.progress"],
    (payload) => {
      if (payload.event === "enrichment.progress" && payload.run_complete !== true) return;
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
    },
    () => {
      void queryClient.invalidateQueries({ queryKey: homeKeys.feed });
    },
  );
  const query = useQuery({
    queryKey: homeKeys.feed,
    queryFn: async () => assertOk(await client.home.list.get()),
  });
  useEffect(() => {
    if (query.data) {
      queryClient.setQueryData(itemKeys.continueWatching, query.data.continue_watching);
    }
  }, [query.data, queryClient]);
  return query;
}

/** Watched-progress fraction per item from the cached continue-watching response.
 *  Reads through `useQueryCacheData` because observers do not re-render on other
 *  keys' cache updates. */
export function useProgressMap(): Record<string, number> {
  const continueWatching = useQueryCacheData<components["schemas"]["ItemSummaryResponse"][]>(
    itemKeys.continueWatching,
  );
  // Memoized on the cached array reference: a fresh object every render would
  // churn HomePage → MediaRow props.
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

/** Cached row for resume affordances; playback discovers its own viewer-bound position. */
export function useResumeRow(itemId: string) {
  const continueWatching = useQueryCacheData<components["schemas"]["ItemSummaryResponse"][]>(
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

/** Entry id for navigation — show id for shows, item id otherwise. */
export { entryId };
