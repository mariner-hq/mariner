import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { itemKeys } from "@/lib/query-keys";

/** All artwork variants (posters, backdrops, stills) for one item — the art
 *  picker's grid (ADR-068 Phase 5). The dialog passes `enabled = open` so a
 *  detail page that never opens the picker makes no images request. */
export function useItemImages(itemId: string, enabled = true) {
  return useQuery({
    queryKey: itemKeys.images(itemId),
    queryFn: async () => assertOk(await client.items.images.get(itemId)),
    enabled: itemId.length > 0 && enabled,
  });
}

/** Promote one variant to the item's effective art for its kind — writes a
 *  metadata override, then refetches the variant list and the item detail so
 *  the picker's highlight and the hero art agree (ADR-068 Phase 5). */
export function useSelectItemImage() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ itemId, imageId }: { itemId: string; imageId: string }) => {
      const result = await client.items.images.select.put(itemId, imageId);
      if (result.error) throw result.error;
    },
    onSuccess: (_data, { itemId }) => {
      // The images key is a child of the detail key, so the detail
      // invalidation would reach it anyway — both are explicit so the picker
      // never depends on that prefix relation.
      void queryClient.invalidateQueries({ queryKey: itemKeys.images(itemId) });
      void queryClient.invalidateQueries({ queryKey: itemKeys.detail(itemId) });
    },
  });
}
