import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { trickplayKeys } from "@/lib/query-keys";

/** Trickplay worker-pool status for one library (queue depth, processed,
 *  generated, already-fresh, failed); a 503 (not configured) surfaces as a query
 *  error. Polls every 10 s while `active` or `queue_depth > 0`, since generation
 *  continues after the enqueue returns. */
export function useTrickplayStatus(libraryId: string, active = false) {
  return useQuery({
    queryKey: trickplayKeys.status(libraryId),
    queryFn: async () => assertOk(await client.libraries.trickplay_status.get(libraryId)),
    enabled: libraryId.length > 0,
    refetchInterval: (query) =>
      active || (query.state.data !== undefined && query.state.data.queue_depth > 0)
        ? 10_000
        : false,
  });
}
