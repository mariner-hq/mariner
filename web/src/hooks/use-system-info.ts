import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { systemKeys } from "@/lib/query-keys";

export function useSystemInfo() {
  return useQuery({
    queryKey: systemKeys.info,
    queryFn: async () => assertOk(await client.system.info.get()),
    // Counters include active sessions and downloads that change from other clients; the
    // expensive aggregates only move on human timescales, so 30 s matches the page's other polls.
    refetchInterval: 30_000,
    refetchOnWindowFocus: true,
  });
}
