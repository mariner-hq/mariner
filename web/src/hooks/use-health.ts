import { useQuery } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { healthKeys } from "@/lib/query-keys";
import { useRemoveItem } from "@/hooks/use-remove-item";

/** The aggregate media health report (missing items, needs-review items,
 *  per-library pipeline status) — the admin Health page's data surface. */
export function useHealth() {
  return useQuery({
    queryKey: healthKeys.all,
    queryFn: async () => assertOk(await client.admin.health.get()),
  });
}

/** Remove a missing item from the library — DB rows and server-owned caches
 *  only; the media file stays on disk and a rescan re-imports it. Refetches
 *  the health report, the library counters, and the removed item's detail. */
export function useRemoveHealthItem() {
  return useRemoveItem(healthKeys.all);
}
