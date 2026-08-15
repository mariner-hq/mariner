import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { smartPlaylistKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type SearchResultItem = components["schemas"]["SearchResultItem"];
type PaginatedMixedItemsResponse = components["schemas"]["PaginatedMixedItemsResponse"];

/** Page size for the evaluated playlist grid. */
const ITEMS_PER_PAGE = 24;

/** One rule clause as the API stores it. `SmartPlaylistRequest.rules` is
 *  typed `unknown`, so the builder's typed shape lives here. Clauses combine
 *  with implicit AND; an empty list matches every item. */
export type SmartPlaylistRulePayload =
  | { field: "genre"; operator: "in" | "not_in"; value: string[] }
  | { field: "year" | "rating"; operator: "eq" | "gt" | "gte" | "lt" | "lte"; value: number }
  | { field: "added_within_days"; value: number }
  | { field: "watched"; value: boolean }
  | { field: "library_type"; operator: "eq" | "not_eq"; value: string }
  | { field: "title"; value: string };

export function useSmartPlaylists() {
  return useQuery({
    queryKey: smartPlaylistKeys.all,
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

/** Items and shows matching a playlist's rules, server-paginated with local
 *  offset accumulation ("Load more" appends) — episodes never appear, they
 *  collapse into their show. */
export function useSmartPlaylistItems(id: string) {
  return usePaginatedQuery<SearchResultItem, PaginatedMixedItemsResponse>({
    queryKey: smartPlaylistKeys.items(id),
    enabled: id.length > 0,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(await client.smart_playlists.items.get(id, { limit: ITEMS_PER_PAGE, offset }));
      return page;
    },
  });
}

export function useCreateSmartPlaylist() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (body: {
      name: string;
      rules: SmartPlaylistRulePayload[];
      sort_order?: string | null;
    }) => assertOk(await client.smart_playlists.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: smartPlaylistKeys.all });
    },
  });
}

export function useDeleteSmartPlaylist() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      await client.smart_playlists.deleteById.delete(id);
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: smartPlaylistKeys.all });
      queryClient.removeQueries({ queryKey: smartPlaylistKeys.detail(id) });
      queryClient.removeQueries({ queryKey: smartPlaylistKeys.items(id) });
    },
  });
}
