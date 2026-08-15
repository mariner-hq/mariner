import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { trickplayKeys } from "@/lib/query-keys";

/** Trickplay worker-pool status for one library — the Scan page's status chip.
 *  A 503 (trickplay not configured) surfaces as a query error and hides the
 *  chip. Polls every 10s because trickplay generation continues after the
 *  scan reports `completed` — the chip must track it to done. */
export function useTrickplayStatus(libraryId: string) {
  return useQuery({
    queryKey: trickplayKeys.status(libraryId),
    queryFn: async () => assertOk(await client.libraries.trickplay_status.get(libraryId)),
    enabled: libraryId.length > 0,
    refetchInterval: 10_000,
  });
}
