import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { userStatsKeys } from "@/lib/query-keys";

/** Per-user watch totals (admin only), used by the user-detail Stats tab. */
export function useUserStats(id: string) {
  return useQuery({
    queryKey: userStatsKeys.detail(id),
    queryFn: async () => assertOk(await client.users.stats.get(id)),
    enabled: id.length > 0,
  });
}
