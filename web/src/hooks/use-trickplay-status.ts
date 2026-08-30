import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { trickplayKeys } from "@/lib/query-keys";

/** Trickplay worker-pool status for one library — the pool snapshot behind
 *  the manual admin "generate thumbnails now" pass (queue depth, processed,
 *  generated, already-fresh, failed). **Retained for that status surface by
 *  user decision (2026-08-30)** — the scan row no longer renders it (trickplay
 *  is deliberately outside the scan pipeline), but the manual-trigger UX is
 *  expected to use it. A 503 (trickplay not configured) surfaces as a query
 *  error. Polls every 10s because generation continues after the enqueue
 *  returns — the caller tracks it to done.
 *
 *  `active` is the caller's run-state signal (the same predicate the admin
 *  pages use to poll the libraries list). The interval gate returns `false`
 *  for an idle library — no N requests/10s for rows that have nothing to
 *  track. `queue_depth > 0` keeps the poll alive if generation outlives the
 *  other persisted statuses. */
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
