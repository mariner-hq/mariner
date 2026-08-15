import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { assertOk } from "@/lib/api";
import { client } from "@/lib/client";
import { usePaginatedQuery } from "@/hooks/use-paginated-query";
import { collectionKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

type SearchResultItem = components["schemas"]["SearchResultItem"];
type PaginatedMixedItemsResponse = components["schemas"]["PaginatedMixedItemsResponse"];

/** Page size for the collection item grid. */
const ITEMS_PER_PAGE = 24;

export function useCollections() {
  return useQuery({
    queryKey: collectionKeys.all,
    queryFn: async () => assertOk(await client.collections.list.get({})),
  });
}

/** Collections with a per-collection `contains_target` flag for one item or
 *  show — the add-to-collection picker probe. Invalidations of
 *  `collectionKeys.all` reach these keys (they share the `collections` prefix). */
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

/** Items and shows of one collection — server-paginated with local offset
 *  accumulation ("Load more" appends), same driver as the library/genre
 *  grids. Episodes never appear: they collapse into their show. */
export function useCollectionItems(id: string) {
  return usePaginatedQuery<SearchResultItem, PaginatedMixedItemsResponse>({
    queryKey: collectionKeys.items(id),
    enabled: id.length > 0,
    pageSize: ITEMS_PER_PAGE,
    queryFn: async (offset) => {
      const page = assertOk(await client.collections.items.get(id, { limit: ITEMS_PER_PAGE, offset }));
      return page;
    },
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

/** Delete a collection — the detail/items queries leave the cache entirely
 *  (the collection no longer exists), and the list refetches. */
export function useDeleteCollection() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async (id: string) => {
      await client.collections.deleteById.delete(id);
    },
    onSuccess: (_data, id) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      queryClient.removeQueries({ queryKey: collectionKeys.detail(id) });
      queryClient.removeQueries({ queryKey: collectionKeys.items(id) });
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
      await client.collections.items.post(collectionId, { media_item_id, show_id });
    },
    onSuccess: (_data, { collectionId }) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      void queryClient.invalidateQueries({ queryKey: collectionKeys.items(collectionId) });
      void queryClient.invalidateQueries({ queryKey: collectionKeys.detail(collectionId) });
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
      await client.collections.items.deleteById.delete(collectionId, targetId);
    },
    onSuccess: (_data, { collectionId }) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.all });
      void queryClient.invalidateQueries({ queryKey: collectionKeys.items(collectionId) });
      void queryClient.invalidateQueries({ queryKey: collectionKeys.detail(collectionId) });
    },
  });
}

export function useReorderCollectionItems() {
  const queryClient = useQueryClient();
  return useMutation({
    mutationFn: async ({
      collectionId,
      order,
    }: {
      collectionId: string;
      order: { media_item_id: string; position: number }[];
    }) => {
      await client.collections.items.order.put(collectionId, { order });
    },
    onSuccess: (_data, { collectionId }) => {
      void queryClient.invalidateQueries({ queryKey: collectionKeys.items(collectionId) });
    },
  });
}
