import { useQueries, useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { personKeys } from "@/lib/query-keys";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { peopleSortParams } from "@/lib/people-sort";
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

/** Resolve person ids to names for display (filter chips, playlist summaries).
 *  One cached detail query per distinct id, shared with [`usePerson`]. */
export function usePersonNames(ids: string[]) {
  const unique = [...new Set(ids)].filter((id) => id.length > 0);
  const queries = useQueries({
    queries: unique.map((id) => ({
      queryKey: personKeys.detail(id),
      queryFn: async () => assertOk(await client.people.getById.get(id)),
      enabled: true,
      staleTime: 5 * 60_000,
    })),
  });
  const names = new Map<string, string>();
  unique.forEach((id, index) => {
    const name = queries[index]?.data?.name;
    if (name) names.set(id, name);
  });
  return names;
}

/** People matching a search term — the person-filter picker's option source.
 *  Disabled for very short terms so it does not fire on every keystroke. */
export function usePersonSearch(query: string) {
  const trimmed = query.trim();
  return useQuery({
    queryKey: personKeys.search(trimmed),
    enabled: trimmed.length >= 2,
    queryFn: async () => {
      const page = assertOk(await client.search.list.get({ q: trimmed, limit: 8 }));
      return page.people;
    },
  });
}

const PEOPLE_PER_PAGE = 24;

/** People in the requested sort order, server-paginated with local offset
 *  accumulation — the people list page. `roles` narrows to people holding a
 *  matching credit (`actor`, `director`, `writer`, …). */
export function usePeopleList(sort: string, roles: string[]) {
  return usePaginatedQuery<PersonResponse>({
    queryKey: personKeys.list(sort, roles),
    enabled: true,
    pageSize: PEOPLE_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(
        await client.people.list.get({
          limit: PEOPLE_PER_PAGE,
          offset,
          ...peopleSortParams(sort),
          ...(roles.length > 0 ? { role: roles.join(",") } : {}),
        }),
      );
      // The endpoint names its array `people`; the shared pager expects `items`.
      return { items: page.people, total: page.total, offset: page.offset };
    },
  });
}
