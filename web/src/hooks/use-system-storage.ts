import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { systemKeys } from "@/lib/query-keys";

/** Storage footprint for the admin overview storage bar. `refetchInterval` is
 *  passed through to `useQuery` (TanStack pauses the poll while unfocused). */
export function useSystemStorage(options?: { refetchInterval?: number | false }) {
  return useQuery({
    queryKey: systemKeys.storage,
    queryFn: async () => assertOk(await client.system.storage.get()),
    ...options,
  });
}
