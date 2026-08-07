import { useMemo } from "react";
import { useQuery } from "@tanstack/react-query";
import { collectionItems, getCollection, mockCollections } from "@/lib/mock";
import { collectionKeys } from "@/lib/query-keys";

export type { MockCollection } from "@/lib/mock";

export function useCollections() {
  return useQuery({
    queryKey: collectionKeys.all,
    queryFn: async () => mockCollections,
    initialData: mockCollections,
  });
}

export function useCollection(id: string) {
  return useQuery({
    queryKey: collectionKeys.detail(id),
    queryFn: async () => getCollection(id),
    initialData: getCollection(id),
  });
}

export function useCollectionItems(id: string) {
  // One computation shared by queryFn and initialData; memoized per id.
  const items = useMemo(() => {
    const collection = getCollection(id);
    return collection ? collectionItems(collection) : [];
  }, [id]);
  return useQuery({
    queryKey: collectionKeys.items(id),
    queryFn: async () => items,
    initialData: items,
  });
}
