import { useQuery } from "@tanstack/react-query";
import { collectionItems, getCollection, mockCollections } from "@/lib/mock";
import { collectionKeys } from "@/lib/query-keys";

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
  const collection = getCollection(id);
  return useQuery({
    queryKey: collectionKeys.items(id),
    queryFn: async () => (collection ? collectionItems(collection) : []),
    initialData: collection ? collectionItems(collection) : [],
  });
}
