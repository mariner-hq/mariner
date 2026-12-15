import { useQuery } from "@tanstack/react-query";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { musicKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

const TRACKS_PER_PAGE = 40;

export function useMusicArtists() {
  return useQuery({
    queryKey: musicKeys.artists,
    queryFn: async ({ signal }) => assertOk(await client.music.artists.get({ signal })),
  });
}

export function useMusicArtist(id: string) {
  return useQuery({
    queryKey: musicKeys.artist(id),
    queryFn: async ({ signal }) => assertOk(await client.music.artists.getById.get(id, { signal })),
  });
}

export function useMusicAlbum(id: string) {
  return useQuery({
    queryKey: musicKeys.album(id),
    enabled: Boolean(id),
    queryFn: async ({ signal }) => assertOk(await client.music.albums.getById.get(id, { signal })),
  });
}

export function useAlbumTracks(id: string) {
  return usePaginatedQuery<components["schemas"]["ItemResponse"]>({
    queryKey: musicKeys.tracks(id),
    enabled: Boolean(id),
    pageSize: TRACKS_PER_PAGE,
    queryFn: async (offset) => assertOk(await client.music.albums.items.get(id, { limit: TRACKS_PER_PAGE, offset })),
  });
}
