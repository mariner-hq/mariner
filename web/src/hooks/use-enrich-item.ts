import { useMutation, useQueryClient } from "@tanstack/react-query";
import { client } from "@/lib/client";
import { healthKeys, itemKeys } from "@/lib/query-keys";

/** Re-run metadata enrichment for one item (`POST /items/{id}/enrich`) — the
 *  Health page's needs-review retry. Refetches the health report so the
 *  resolved item leaves the needs-review bucket, plus the item's detail —
 *  enrichment rewrites its effective metadata. */
export function useEnrichItem() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.enrichment.items.enrich.post(id);
      if (result.error) throw result.error;
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: healthKeys.all });
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(id) });
    },
  });
}
