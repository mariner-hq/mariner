import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { healthKeys } from "@/lib/query-keys";
import type { BulkEnrichmentRequest, PendingFilter } from "../lib/media-health";

export const PENDING_PAGE_SIZE = 25;

/** One page of the unified pending list. The UI never asks for `limit=0`; that
 *  is the agent/bulk path. Keys live under `healthKeys` so the existing health
 *  invalidation refreshes the table too. */
export function usePendingEnrichmentPage(filter: PendingFilter, page: number) {
  return useQuery({
    queryKey: healthKeys.pending(filter, page, PENDING_PAGE_SIZE),
    queryFn: async () =>
      assertOk(
        await client.enrichment.admin.pending.get({
          type: filter.type || undefined,
          library_id: filter.libraryId || undefined,
          bucket: filter.bucket || undefined,
          page,
          limit: PENDING_PAGE_SIZE,
        }),
      ),
    placeholderData: (prev) => prev,
  });
}

/** Enqueue one durable auto/apply job. Health refreshes when the job reaches a
 *  terminal state via the `job.updated` subscription in `useHealth`. */
export function useEnqueueEnrichment() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (body: BulkEnrichmentRequest) =>
      assertOk(await client.enrichment.admin.list.post(body)),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: healthKeys.all });
    },
  });
}
