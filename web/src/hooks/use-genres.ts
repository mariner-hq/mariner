import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { genreKeys } from "@/lib/query-keys";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import type { components } from "@/types/api";

/** A genre with its item count. */
export function useGenre(id: string) {
  return useQuery({
    queryKey: genreKeys.detail(id),
    queryFn: async () => assertOk(await client.genres.getById.get(id)),
    enabled: id.length > 0,
  });
}

const ITEMS_PER_PAGE = 24;

type SearchResultItem = components["schemas"]["SearchResultItem"];
type PaginatedMixedItemsResponse = components["schemas"]["PaginatedMixedItemsResponse"];

/** Items tagged with a genre, server-paginated with local offset accumulation.
 *  TV hits surface as their show (episodes roll up) — the same union shape as
 *  search. */
export function useGenreItems(id: string) {
  return usePaginatedQuery<SearchResultItem, PaginatedMixedItemsResponse>({
    queryKey: genreKeys.items(id, ITEMS_PER_PAGE),
    enabled: id.length > 0,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(await client.genres.items.get(id, { limit: ITEMS_PER_PAGE, offset }));
      return page;
    },
  });
}
