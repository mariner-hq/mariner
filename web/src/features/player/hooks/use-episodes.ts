import { useInfiniteQuery, useQuery } from "@tanstack/react-query";
import { useEffect } from "react";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { playerKeys } from "@/lib/query-keys";
import { useProtectedViewer } from "@/hooks/use-auth";
import { validSnapshot } from "@/lib/playback-sync";

/** Both playback and manual navigation observe the same forward query.
 * A failed lookup must settle promptly for end-of-media handling; manual
 * navigation owns the retry. */
export function useEpisodeNeighbour(itemId: string, direction: "previous" | "next", enabled = true) {
  const forward = direction === "next";
  return useQuery({
    queryKey: forward ? playerKeys.nextUp(itemId) : playerKeys.previous(itemId),
    enabled: Boolean(itemId) && enabled,
    queryFn: async ({ signal }) => {
      const endpoints = client.playback.items;
      const endpoint = forward ? endpoints.next_up : endpoints.previous_episode;
      const result = await endpoint.get(itemId, { signal });
      if (forward && result.error?.code === "not_found") return null;
      if (!result.data && result.response.status === 204) return null;
      return assertOk(result);
    },
    staleTime: 60_000,
    refetchOnWindowFocus: false,
    retry: false,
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
      assertOk(await client.shows.seasons.items.get(seasonId, {
        offset: pageParam, limit: PAGE_SIZE, presentable_only: true,
      }, { signal })),
    getNextPageParam: ({ offset, items, total }) => {
      const next = offset + items.length;
      return items.length && next < total ? next : undefined;
    },
  });
  const { data, fetchNextPage, hasNextPage, fetchStatus, isError } = query;
  // Only walk as far as the playing row. Other seasons load on demand.
  useEffect(() => {
    if (!currentId || !hasNextPage || fetchStatus !== "idle" || isError) return;
    if (!data?.pages.some(page => page.items.some(item => item.id === currentId))) {
      void fetchNextPage();
    }
  }, [currentId, data, fetchNextPage, hasNextPage, fetchStatus, isError]);
  return query;
}

export function useEpisodeProgress(ids: string[]) {
  const viewer = useProtectedViewer();
  return useQuery({
    queryKey: playerKeys.episodeProgress(ids, viewer),
    enabled: ids.length > 0 && Boolean(viewer),
    gcTime: 0,
    retry: false,
    queryFn: async ({ signal }) => {
      const result = await client.playback.playback_sync.snapshots.post({ item_ids: ids }, { signal });
      if (result.data?.version !== 1 || !Array.isArray(result.data.items)) throw new Error("Playback snapshots unavailable");
      const missing = new Set(ids);
      for (const { media_item_id: id, snapshot } of result.data.items) {
        if (!missing.delete(id) || (snapshot !== null &&
          (!validSnapshot(snapshot, viewer, id) || snapshot.outcome !== "current"))) {
          throw new Error("Invalid playback snapshot");
        }
      }
      if (missing.size) throw new Error("Incomplete playback snapshots");
      return result.data;
    },
    select: ({ items }) => new Map(items.map(item => [item.media_item_id, item.snapshot?.state])),
  });
}
