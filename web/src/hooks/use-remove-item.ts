import { useMutation, useQueryClient } from "@tanstack/react-query";
import { client } from "@/lib/client";
import { itemKeys, libraryKeys } from "@/lib/query-keys";

/** Remove one item from the library — DB rows and server-owned caches only;
 *  the media file stays on disk and a rescan re-imports it. Shared by the
 *  admin Duplicates and Health pages: `listKey` is the owning page's list
 *  query (duplicate groups or health report), which is refetched alongside
 *  the library counters and the removed item's detail entry. */
export function useRemoveItem(listKey: readonly unknown[]) {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      const result = await client.items.deleteById.delete(id);
      if (result.error) throw result.error;
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: listKey });
      void queryClient.invalidateQueries({ queryKey: libraryKeys.all });
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(id) });
    },
  });
}
