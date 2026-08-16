import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { trickplayKeys } from "@/lib/query-keys";

/** Trickplay worker-pool status for one library — the Scan page's status chip.
 *  A 503 (trickplay not configured) surfaces as a query error and hides the
 *  chip. Polls every 10s because trickplay generation continues after the
 *  scan reports `completed` — the chip must track it to done.
 *
 *  `active` is the caller's run-state signal (scan/enrichment/probe running,
 *  the same predicate the admin pages use to poll the libraries list). The
 *  interval gate returns `false` for an idle library — no N requests/10s for
 *  rows that have nothing to track. `queue_depth > 0` keeps the poll alive
 *  if trickplay generation outlives the persisted probe/enrichment statuses
 *  (probe feeds trickplay and flips to `done` independently). */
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
