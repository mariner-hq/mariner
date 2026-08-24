import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { genreKeys } from "@/lib/query-keys";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import type { LibraryItemResponse } from "@/lib/library-item";

/** A genre with its item count. */
export function useGenre(id: string) {
  return useQuery({
    queryKey: genreKeys.detail(id),
    queryFn: async () => assertOk(await client.genres.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** All genres, each with its item count — the genres list page. */
export function useGenres() {
  return useQuery({
    queryKey: genreKeys.list,
    queryFn: async () => assertOk(await client.genres.list.get()),
  });
}

const ITEMS_PER_PAGE = 24;

/** Items tagged with a genre, server-paginated with local offset accumulation.
 *  TV hits surface as their show entry (episodes roll up). */
export function useGenreItems(id: string) {
  return usePaginatedQuery<LibraryItemResponse>({
    queryKey: genreKeys.items(id, ITEMS_PER_PAGE),
    enabled: id.length > 0,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(await client.genres.items.get(id, { limit: ITEMS_PER_PAGE, offset }));
      return page;
    },
  });
}
