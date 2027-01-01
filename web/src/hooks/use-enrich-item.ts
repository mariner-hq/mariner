import { assertSuccess } from "@/lib/api";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { client } from "@/lib/client";
import { healthKeys, itemKeys } from "@/lib/query-keys";

/** Re-runs enrichment for one item (the Health page's retry). Invalidating
 *  health lets the item leave its bucket; the detail query shows the new
 *  metadata. */
export function useEnrichItem() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.enrichment.items.enrich.post(id);
      assertSuccess(result);
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: healthKeys.all });
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(id) });
    },
  });
}
