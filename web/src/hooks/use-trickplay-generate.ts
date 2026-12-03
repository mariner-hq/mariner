import { useMutation, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { trickplayKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type TrickplayGenerateResponse = components["schemas"]["TrickplayGenerateResponse"];

/** Triggers an admin thumbnail pass (every library when `libraryId` is
 *  undefined). Repeated passes are idempotent because the DB is the queue;
 *  success invalidates the per-library status query. */
export function useGenerateTrickplay(libraryId?: string) {
  const queryClient = useQueryClient();
  return useMutation<TrickplayGenerateResponse, unknown, void>({
    mutationFn: async () => {
      const result = await client.admin.trickplay.generate.post({
        library_id: libraryId ?? null,
      });
      return assertOk(result);
    },
    onSuccess: () => {
      if (libraryId) {
        void queryClient.invalidateQueries({ queryKey: trickplayKeys.status(libraryId) });
      }
    },
  });
}
