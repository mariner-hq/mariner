import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { browseKeys, duplicateKeys, itemKeys, libraryKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type DuplicateResolutionAction = components["schemas"]["DuplicateResolutionAction"];

/** Detection is an admin-cold full scan, so keep the result fresh for minutes to stop
 *  focus-refetch re-running it on every tab switch. */
const DUPLICATES_STALE_MS = 5 * 60 * 1000;

/** Unresolved duplicate groups; detection is identity-first, then size+duration. */
export function useDuplicates() {
  return useQuery({
    queryKey: duplicateKeys.all,
    queryFn: async () => assertOk(await client.admin.duplicates.get()),
    staleTime: DUPLICATES_STALE_MS,
  });
}

/** Resolved groups — the undo list (bounded server-side). */
export function useResolvedDuplicates() {
  return useQuery({
    queryKey: duplicateKeys.resolved,
    queryFn: async () => assertOk(await client.admin.duplicates.resolved.get()),
    staleTime: DUPLICATES_STALE_MS,
  });
}

/** Acknowledge (keep all) or remove members (DB rows only — files stay on disk); the
 *  resolution persists, so the group never returns. Refetches both lists, library
 *  counters, and on a removal the removed items and browse listings. */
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

