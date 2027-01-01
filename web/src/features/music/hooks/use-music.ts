import { useQuery } from "@tanstack/react-query";
import { useQueryCacheData } from "@/hooks/use-query-cache";
import { rowId, usePaginatedQuery } from "@/hooks/use-paginated-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { homeKeys, musicKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

const TRACKS_PER_PAGE = 40;

/** Album summaries lack art. Reuse an existing Home cache without fetching it on deep links. */
export function useCachedAlbumCovers() {
  const feed = useQueryCacheData<components["schemas"]["HomeResponse"]>(homeKeys.feed);
  const covers = new Map<string, string>();
  for (const row of feed?.recently_added ?? []) {
    if (row.library.type !== "music") continue;
    for (const entry of row.recently_added) {
      if (entry.kind === "music" && entry.item.album_id && entry.item.poster_url) {
        covers.set(entry.item.album_id, entry.item.poster_url);
      }
    }
  }
  return covers;
}

export function useMusicArtists(visit?: string) {
  return usePaginatedQuery<components["schemas"]["ArtistResponse"]>({
    visit,
    queryKey: musicKeys.artists,
    enabled: true,
    identity: rowId,
    queryFn: async (offset, _cursor, signal) =>
      assertOk(await client.music.artists.get({ offset }, { signal })),
  });
}

export function useMusicArtist(id: string, visit?: string) {
  type Detail = components["schemas"]["ArtistDetailResponse"];
  type Albums = Detail & { items: Detail["albums"]; total: number };
  return usePaginatedQuery<Detail["albums"][number], Albums>({
    visit,
    queryKey: musicKeys.artist(id),
    enabled: Boolean(id),
    identity: rowId,
    queryFn: async (offset, _cursor, signal) => {
      const detail = assertOk(await client.music.artists.getById.get(id, { offset }, { signal }));
      return { ...detail, items: detail.albums, total: detail.artist.album_count };
    },
  });
}

export function useMusicAlbum(id: string) {
  return useQuery({
    queryKey: musicKeys.album(id),
    enabled: Boolean(id),
    queryFn: async ({ signal }) => assertOk(await client.music.albums.getById.get(id, { signal })),
  });
}

export function useAlbumTracks(id: string, visit?: string) {
  return usePaginatedQuery<components["schemas"]["ItemSummaryResponse"]>({
    visit,
    queryKey: musicKeys.tracks(id),
    enabled: Boolean(id),
    identity: rowId,
    queryFn: async (offset, _cursor, signal) => assertOk(await client.music.albums.items.get(id, { limit: TRACKS_PER_PAGE, offset }, { signal })),
  });
}
