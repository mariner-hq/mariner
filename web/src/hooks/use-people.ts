import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { personKeys } from "@/lib/query-keys";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import type { components } from "@/types/api";

type PersonResponse = components["schemas"]["PersonResponse"];

/** A person (actor/director) — headshot, name, credit count. */
export function usePerson(id: string) {
  return useQuery({
    queryKey: personKeys.detail(id),
    queryFn: async () => assertOk(await client.people.getById.get(id)),
    enabled: id.length > 0,
  });
}

const PEOPLE_PER_PAGE = 24;

/** People ordered by credit count (descending), server-paginated with local
 *  offset accumulation — the people list page. */
export function usePeopleList() {
  return usePaginatedQuery<PersonResponse>({
    queryKey: personKeys.list,
    enabled: true,
    pageSize: PEOPLE_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(await client.people.list.get({ limit: PEOPLE_PER_PAGE, offset }));
      // The endpoint names its array `people`; the shared pager expects `items`.
      return { items: page.people, total: page.total, offset: page.offset };
    },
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
