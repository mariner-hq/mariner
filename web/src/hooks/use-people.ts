import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { personKeys } from "@/lib/query-keys";

/** A person (actor/director) — headshot, name, credit count. */
export function usePerson(id: string) {
  return useQuery({
    queryKey: personKeys.detail(id),
    queryFn: async () => assertOk(await client.people.getById.get(id)),
    enabled: id.length > 0,
  });
}

/** The person's credits (items they're cast in or crew on), paginated. */
export function usePersonCredits(id: string, limit = 24) {
  return useQuery({
    queryKey: personKeys.credits(id),
    queryFn: async () => assertOk(await client.people.credits.get(id, { limit })),
    enabled: id.length > 0,
  });
}
