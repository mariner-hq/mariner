import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { browseKeys, duplicateKeys, itemKeys, libraryKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type DuplicateResolutionAction = components["schemas"]["DuplicateResolutionAction"];

/** Duplicate detection is an admin-cold full scan; keep the result fresh for a
 *  few minutes so focus-refetch does not re-run it on every tab switch. */
const DUPLICATES_STALE_MS = 5 * 60 * 1000;

/** Unresolved probable duplicate groups — the admin Duplicates page's list.
 *  Detection is identity-first (same provider match) then size+duration. */
export function useDuplicates() {
  return useQuery({
    queryKey: duplicateKeys.all,
    queryFn: async () => assertOk(await client.admin.duplicates.get()),
    staleTime: DUPLICATES_STALE_MS,
  });
}

/** Groups the admin has already resolved — the subtle undo list (bounded
 *  server-side). */
export function useResolvedDuplicates() {
  return useQuery({
    queryKey: duplicateKeys.resolved,
    queryFn: async () => assertOk(await client.admin.duplicates.resolved.get()),
    staleTime: DUPLICATES_STALE_MS,
  });
}

/** Resolve a duplicate group: acknowledge (keep all) or remove the listed
 *  members (DB rows only — files stay on disk). Persisted, so the group never
 *  returns. Refetches both lists, the library counters, and — on a removal —
 *  the removed items' details and the browse listings. */
export function useResolveDuplicates() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (input: {
      groupKey: string;
      action: DuplicateResolutionAction;
      itemIds: string[];
    }) => {
      const result = await client.admin.duplicates.resolve.post({
        group_key: input.groupKey,
        action: input.action,
        item_ids: input.itemIds,
      });
      if (result.error) throw result.error;
    },
    onSuccess: (_data, input) => {
      // `duplicateKeys.all` prefix-matches `resolved` too.
      void queryClient.invalidateQueries({ queryKey: duplicateKeys.all });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      if (input.action === "remove") {
        for (const id of input.itemIds) {
          void queryClient.invalidateQueries({ queryKey: itemKeys.detail(id), exact: true });
        }
        void queryClient.invalidateQueries({ queryKey: browseKeys.all });
      }
    },
  });
}

/** Revert a resolution so the group returns to the queue. Idempotent. */
export function useUndoDuplicateResolution() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (groupKey: string) => {
      const result = await client.admin.duplicates.undo.post({ group_key: groupKey });
      if (result.error) throw result.error;
    },
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: duplicateKeys.all });
    },
  });
}

