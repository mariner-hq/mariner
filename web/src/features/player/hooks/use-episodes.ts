import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { playerKeys } from "@/lib/query-keys";

export function usePreviousEpisode(itemId: string) {
  return useQuery({
    queryKey: playerKeys.previous(itemId),
    enabled: Boolean(itemId),
    queryFn: async ({ signal }) => {
      const result = await client.playback.items.previous_episode.get(itemId, { signal });
      return result.response.status === 204 ? null : assertOk(result);
    },
    refetchOnWindowFocus: false,
  });
}

export function useEpisodeSeasons(showId: string) {
  return useQuery({
    queryKey: playerKeys.seasons(showId),
    queryFn: async ({ signal }) => assertOk(await client.shows.seasons.get(showId, { signal })),
  });
}

// One read-only playback snapshot batch per catalog page.
const PAGE_SIZE = 50;

export function useEpisodes(seasonId: string, currentId: string | null) {
  const query = useInfiniteQuery({
    queryKey: playerKeys.episodes(seasonId),
    initialPageParam: 0,
    queryFn: async ({ pageParam, signal }) =>
      assertOk(await client.shows.seasons.items.get(seasonId, { offset: pageParam, limit: PAGE_SIZE }, { signal })),
    getNextPageParam: ({ offset, items, total }) => {
      const next = offset + items.length;
      return items.length && next < total ? next : undefined;
    },
  });
  const { data, fetchNextPage, hasNextPage, isFetching, isError } = query;
  // Only walk as far as the playing row. Other seasons load on demand.
  useEffect(() => {
    if (!currentId || !hasNextPage || isFetching || isError) return;
    if (!data?.pages.some(page => page.items.some(item => item.id === currentId))) {
      void fetchNextPage();
    }
  }, [currentId, data, fetchNextPage, hasNextPage, isFetching, isError]);
  return query;
}

export function useEpisodeProgress(ids: string[]) {
  return useQuery({
    queryKey: playerKeys.episodeProgress(ids),
    enabled: ids.length > 0,
    gcTime: 0,
    queryFn: async ({ signal }) => {
      const result = await client.playback.playback_sync.snapshots.post({ item_ids: ids }, { signal });
      if (!result.data) throw new Error("Playback snapshots unavailable");
      return result.data;
    },
    select: ({ items }) => new Map(items.map(item => [item.media_item_id, item.snapshot?.state])),
  });
}
