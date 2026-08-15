import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { systemKeys } from "@/lib/query-keys";

/** Storage footprint: per-library bytes, data-dir disk usage (admin overview
 *  storage summary bar). */
export function useSystemStorage() {
  return useQuery({
    queryKey: systemKeys.storage,
    queryFn: async () => assertOk(await client.system.storage.get()),
  });
}
