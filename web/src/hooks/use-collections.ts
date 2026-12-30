import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertSuccess, assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { browseKeys, collectionKeys } from "@/lib/query-keys";

export function useCollections() {
  return useQuery({
    queryKey: collectionKeys.all,
    queryFn: async () => assertOk(await client.collections.list.get({})),
  });
}

/** Collections with a per-collection `contains_target` flag for one item or
 *  show — the add-to-collection picker probe. Sharing the `collections` prefix
 *  means `collectionKeys.all` invalidations reach these keys. */
export function useCollectionsContaining(targetKind: "item" | "show", targetId: string) {
  return useQuery({
    queryKey: [...collectionKeys.all, "contains", targetKind, targetId] as const,
    enabled: targetId.length > 0,
    queryFn: async () =>
      assertOk(
        await client.collections.list.get(
          targetKind === "item"
            ? { contains_item_id: targetId }
            : { contains_show_id: targetId },
        ),
      ),
  });
}

export function useCollection(id: string) {
  return useQuery({
    queryKey: collectionKeys.detail(id),
    queryFn: async () => assertOk(await client.collections.getById.get(id)),
    enabled: id.length > 0,
  });
}

export function useCreateCollection() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (name: string) => assertOk(await client.collections.list.post({ name })),
    onSuccess: () => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
    },
  });
}

export function useUpdateCollection() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({ id, name }: { id: string; name: string }) =>
      assertOk(await client.collections.update.put(id, { name })),
    onSuccess: (_data, { id }) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      void queryClient.invalidateQueries({ queryKey: collectionKeys.detail(id) });
    },
  });
}

/** Delete a collection — detail/items queries leave the cache entirely (the
 *  collection no longer exists), and the list refetches. */
export function useDeleteCollection() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      assertSuccess(await client.collections.deleteById.delete(id));
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      queryClient.removeQueries({ queryKey: collectionKeys.detail(id) });
      queryClient.removeQueries({ queryKey: browseKeys.scope("collection", id) });
    },
  });
}

/** Add/remove both refresh the item grid and the counts (list + detail).
 *  Exactly one of `media_item_id` / `show_id` identifies the target. */
export function useAddToCollection() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({
      collectionId,
      media_item_id,
      show_id,
    }: {
      collectionId: string;
      media_item_id?: string;
      show_id?: string;
    }) => {
      assertSuccess(await client.collections.items.post(collectionId, { media_item_id, show_id }));
    },
    onSuccess: (_data, { collectionId }) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      void queryClient.invalidateQueries({ queryKey: collectionKeys.detail(collectionId) });
      // The member grid is a browse query — without this the card stays until remount.
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("collection", collectionId),
      });
    },
  });
}

export function useRemoveFromCollection() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({
      collectionId,
      media_item_id,
      show_id,
    }: {
      collectionId: string;
      media_item_id?: string;
      show_id?: string;
    }) => {
      const targetId = media_item_id ?? show_id;
      if (!targetId) return;
      // The route's `{itemId}` slot serves both membership kinds.
      assertSuccess(await client.collections.items.deleteById.delete(collectionId, targetId));
    },
    onSuccess: (_data, { collectionId }) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      void queryClient.invalidateQueries({
        queryKey: browseKeys.scope("collection", collectionId),
      });
      void queryClient.invalidateQueries({ queryKey: collectionKeys.detail(collectionId) });
    },
  });
}

