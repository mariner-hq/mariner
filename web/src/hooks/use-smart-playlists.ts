import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertSuccess, assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { smartPlaylistKeys } from "@/lib/query-keys";
import { entryId, type LibraryItemResponse } from "@/lib/library-item";
import type { components } from "@/types/api";

export type SmartPlaylistRequest = components["schemas"]["SmartPlaylistRequest"];
/** The stored rule tree the builder compiles (the API models it as JSON). */
export type SmartPlaylistRules = SmartPlaylistRequest["rules"];

const ITEMS_PER_PAGE = 24;

export function useSmartPlaylists() {
  return useQuery({
    queryKey: smartPlaylistKeys.list,
    queryFn: async () => assertOk(await client.smart_playlists.list.get()),
  });
}

export function useSmartPlaylist(id: string) {
  return useQuery({
    queryKey: smartPlaylistKeys.detail(id),
    queryFn: async () => assertOk(await client.smart_playlists.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** Items and shows matching a saved filter, cached as offset pages
 *  ("Load more" appends); episodes collapse into their show. */
export function useSmartPlaylistItems(id: string, visit?: string) {
  return usePaginatedQuery<LibraryItemResponse>({
    visit,
    queryKey: smartPlaylistKeys.items(id),
    enabled: id.length > 0,
    identity: entryId,
    queryFn: async (offset, _cursor, signal) => {
      const page = assertOk(await client.smart_playlists.items.get(id, { limit: ITEMS_PER_PAGE, offset }, { signal }));
      return { items: page.items, offset: page.offset, total: page.total };
    },
  });
}

/**
 * Live match count for a draft playlist — one `POST /browse` with `limit: 1`, reading
 * only the total. The builder debounces the draft so typing doesn't fire per keystroke.
 */
export function useSmartPlaylistPreview(filter: SmartPlaylistRules, sorts: string[]) {
  return useQuery({
    queryKey: smartPlaylistKeys.preview(filter ?? null, sorts),
    queryFn: async () => {
      const page = assertOk(
        await client.browse.list.post({
          scope: { kind: "all" },
          filter,
          sorts,
          offset: 0,
          limit: 1,
        }),
      );
      return page.total;
    },
  });
}

export function useCreateSmartPlaylist() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (body: SmartPlaylistRequest) =>
      assertOk(await client.smart_playlists.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: smartPlaylistKeys.all });
    },
  });
}

/** Fully replace a playlist's definition (PUT semantics: name, rules, sorts). */
export function useUpdateSmartPlaylist() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ id, ...body }: { id: string } & SmartPlaylistRequest) =>
      assertOk(await client.smart_playlists.update.put(id, body)),
    onSuccess: (_playlist, { id }) => {
      void queryClient.invalidateQueries({ queryKey: smartPlaylistKeys.all });
      void queryClient.invalidateQueries({ queryKey: smartPlaylistKeys.detail(id) });
      void queryClient.invalidateQueries({ queryKey: smartPlaylistKeys.items(id) });
    },
  });
}

export function useDeleteSmartPlaylist() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      assertSuccess(await client.smart_playlists.deleteById.delete(id));
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: smartPlaylistKeys.all });
      queryClient.removeQueries({ queryKey: smartPlaylistKeys.detail(id) });
      queryClient.removeQueries({ queryKey: smartPlaylistKeys.items(id) });
    },
  });
}
