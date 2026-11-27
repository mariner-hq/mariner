import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { systemKeys } from "@/lib/query-keys";

/** Server identity + counters (admin overview system card and stat tiles). */
export function useSystemInfo() {
  return useQuery({
    queryKey: systemKeys.info,
    queryFn: async () => assertOk(await client.system.info.get()),
    // The overview's counters include active sessions and downloads, which
    // change from other clients. The expensive part (twelve aggregates) only
    // moves on human timescales, so 30 s matches the page's other polls.
    refetchInterval: 30_000,
    refetchOnWindowFocus: true,
  });
}
