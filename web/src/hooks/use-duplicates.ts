import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { duplicateKeys, libraryKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type DuplicateResolutionAction = components["schemas"]["DuplicateResolutionAction"];

/** Unresolved probable duplicate groups — the admin Duplicates page's list.
 *  Detection is identity-first (same provider match) then size+duration. */
export function useDuplicates() {
  return useQuery({
    queryKey: duplicateKeys.all,
    queryFn: async () => assertOk(await client.admin.duplicates.get()),
  });
}

/** Groups the admin has already resolved — the subtle undo list. */
export function useResolvedDuplicates() {
  return useQuery({
    queryKey: duplicateKeys.resolved,
    queryFn: async () => assertOk(await client.admin.duplicates.resolved.get()),
  });
}

/** Resolve a duplicate group: acknowledge (keep all) or remove the listed
 *  members (DB rows only — files stay on disk). Persisted, so the group never
 *  returns. Refetches both lists and the library counters. */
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
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: duplicateKeys.all });
      void queryClient.invalidateQueries({ queryKey: duplicateKeys.resolved });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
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
      void queryClient.invalidateQueries({ queryKey: duplicateKeys.resolved });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
    },
  });
}
