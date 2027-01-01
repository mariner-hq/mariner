import { assertSuccess } from "@/lib/api";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { client } from "@/lib/client";
import { itemKeys, libraryKeys } from "@/lib/query-keys";

/** Remove one item from the library — DB rows and server caches only; the file stays
 *  on disk. `listKey` is the owning page's list query, refetched with the counters. */
export function useRemoveItem(listKey: readonly unknown[]) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.items.deleteById.delete(id);
      assertSuccess(result);
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: listKey });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(id) });
    },
  });
}
