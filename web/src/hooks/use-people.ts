import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { personKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

/** A person (actor/director) — headshot, name, credit count. */
export function usePerson(id: string) {
  return useQuery({
    queryKey: personKeys.detail(id),
    queryFn: async () => assertOk(await client.people.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** All people, each with their credit count — the people list page. */
export function usePeopleList() {
  return useQuery({
    queryKey: personKeys.list,
    queryFn: async () => assertOk(await client.people.list.get()),
  });
}

/** The person's credits (tagged library entries they're cast in or crew on:
 *  playable items and whole shows), paginated. */
export function usePersonCredits(id: string, limit = 24) {
  return useQuery<components["schemas"]["PaginatedLibraryItemsResponse"]>({
    queryKey: personKeys.credits(id),
    queryFn: async () => assertOk(await client.people.credits.get(id, { limit })),
    enabled: id.length > 0,
  });
}
