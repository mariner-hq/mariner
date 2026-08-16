import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { systemKeys } from "@/lib/query-keys";

/** Storage footprint: per-library bytes, data-dir disk usage (admin overview
 *  storage summary bar). `options.refetchInterval` is passed through to
 *  `useQuery` — the overview page polls while it sits open (TanStack's
 *  visibility-aware interval: paused while the tab is unfocused). */
export function useSystemStorage(options?: { refetchInterval?: number | false }) {
  return useQuery({
    queryKey: systemKeys.storage,
    queryFn: async () => assertOk(await client.system.storage.get()),
    ...options,
  });
}
