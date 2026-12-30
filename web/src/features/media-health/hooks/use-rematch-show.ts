import { assertSuccess } from "@/lib/api";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { client } from "@/lib/client";
import { healthKeys } from "@/lib/query-keys";

/** Re-run the existing show enrichment/rematch path from the health page. */
export function useRematchShow() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (showId: string) => {
      const result = await client.shows.enrich.post(showId);
      assertSuccess(result);
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: healthKeys.all });
    },
  });
}
