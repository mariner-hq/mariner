import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { genreKeys } from "@/lib/query-keys";

/** A genre with its item count. */
export function useGenre(id: string) {
  return useQuery({
    queryKey: genreKeys.detail(id),
    queryFn: async () => assertOk(await client.genres.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** All genres, each with its item count — the genres list page and the
 *  filter sheet's genre picker. Viewer-scoped: only genres with visible
 *  content appear. */
export function useGenres() {
  return useQuery({
    queryKey: genreKeys.list,
    queryFn: async () => assertOk(await client.genres.list.get()),
  });
}
