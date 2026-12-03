import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { itemKeys } from "@/lib/query-keys";

/** All artwork variants for one item — the picker's grid. Callers pass
 *  `enabled = open` so a closed picker makes no request. */
export function useItemImages(itemId: string, enabled = true) {
  return useQuery({
    queryKey: itemKeys.images(itemId),
    queryFn: async () => assertOk(await client.items.images.get(itemId)),
    enabled: itemId.length > 0 && enabled,
  });
}

/** Promote a variant to the item's effective art: write the override, then refetch
 *  the variant list and detail so the picker highlight and hero agree. */
export function useSelectItemImage() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ itemId, imageId }: { itemId: string; imageId: string }) => {
      const result = await client.items.images.select.put(itemId, imageId);
      if (result.error) throw result.error;
    },
    onSuccess: (_data, { itemId }) => {
      // Both are explicit though the images key is a child of the detail key, so
      // the picker never depends on that prefix relation.
      void queryClient.invalidateQueries({ queryKey: itemKeys.images(itemId) });
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(itemId) });
    },
  });
}
