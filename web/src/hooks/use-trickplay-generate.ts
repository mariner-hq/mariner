import { useMutation, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { trickplayKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type TrickplayGenerateResponse = components["schemas"]["TrickplayGenerateResponse"];

/** Trigger the admin "generate thumbnails now" pass — optionally scoped to one
 *  library (`libraryId` undefined = every library). The server enqueues
 *  non-blockingly through the worker pool and returns the accepted batch
 *  (`total_pending` / `enqueued` / `dropped`); the DB is the queue, so repeated
 *  passes are idempotent. The per-library status query is invalidated on
 *  success so the Scan page's chip polls the new queue to done. */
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
