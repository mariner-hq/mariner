import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeMovieEntry } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import {
  useAddToCollection,
  useCollection,
  useCollectionItems,
  useCollections,
  useCreateCollection,
  useDeleteCollection,
  useRemoveFromCollection,
  useReorderCollectionItems,
  useUpdateCollection,
} from "@/hooks/use-collections";
import { collectionKeys } from "@/lib/query-keys";
import { entryId } from "@/lib/library-item";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("collections.list.get");
const listPostMock = mocks("collections.list.post");
const getByIdMock = mocks("collections.getById.get");
const updatePutMock = mocks("collections.update.put");
const deleteMock = mocks("collections.deleteById.delete");
const itemsGetMock = mocks("collections.items.get");
const itemsPostMock = mocks("collections.items.post");
const itemsDeleteMock = mocks("collections.items.deleteById.delete");
const orderPutMock = mocks("collections.items.order.put");

const PAGE_SIZE = 24;
const COLLECTION = { id: "col-1", name: "Sci-Fi", item_count: 2, created_at: 1, updated_at: 1 };

beforeEach(() => {
  listGetMock.mockReset();
  listPostMock.mockReset();
  getByIdMock.mockReset();
  updatePutMock.mockReset();
  deleteMock.mockReset();
  itemsGetMock.mockReset();
  itemsPostMock.mockReset();
  itemsDeleteMock.mockReset();
  orderPutMock.mockReset();
});

/** Wrapper exposing the QueryClient so cache behavior can be asserted. */
function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

describe("useCollections", () => {
  it("fetches the collections list", async () => {
    listGetMock.mockResolvedValue(apiOk([COLLECTION]));

    const { result } = renderHookWithProvider(() => useCollections());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual([COLLECTION]);
    expect(listGetMock).toHaveBeenCalledWith({});
  });
});

describe("useCollection", () => {
  it("fetches a collection by id", async () => {
    getByIdMock.mockResolvedValue(apiOk(COLLECTION));

    const { result } = renderHookWithProvider(() => useCollection("col-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(COLLECTION);
    expect(getByIdMock).toHaveBeenCalledWith("col-1");
  });

  it("surfaces a 404 as an error", async () => {
    getByIdMock.mockResolvedValue({ data: undefined, error: { code: "not_found", message: "not found" } });

    const { result } = renderHookWithProvider(() => useCollection("nope"));
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
  });
});

describe("useCollectionItems", () => {
  it("fetches the first page of items", async () => {
    const items = [makeMovieEntry({ id: "item-1" }), makeMovieEntry({ id: "item-2" })];
    itemsGetMock.mockResolvedValue(apiOk({ items, total: 2, offset: 0, limit: PAGE_SIZE }));

    const { result } = renderHookWithProvider(() => useCollectionItems("col-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.items).toHaveLength(2);
    expect(result.current.total).toBe(2);
    expect(result.current.hasMore).toBe(false);
    expect(itemsGetMock).toHaveBeenCalledWith("col-1", { limit: PAGE_SIZE, offset: 0 });
  });

  it("loadMore appends the next page", async () => {
    const page1 = Array.from({ length: PAGE_SIZE }, (_, i) => makeMovieEntry({ id: `p1-${i}` }));
    const page2 = [makeMovieEntry({ id: "p2-0" })];
    itemsGetMock
      .mockResolvedValueOnce(apiOk({ items: page1, total: PAGE_SIZE + 1, offset: 0, limit: PAGE_SIZE }))
      .mockResolvedValueOnce(apiOk({ items: page2, total: PAGE_SIZE + 1, offset: PAGE_SIZE, limit: PAGE_SIZE }));

    const { result } = renderHookWithProvider(() => useCollectionItems("col-1"));
    await vi.waitFor(() => expect(result.current.items).toHaveLength(PAGE_SIZE));
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await vi.waitFor(() => expect(result.current.items).toHaveLength(PAGE_SIZE + 1));
    expect(entryId(result.current.items[PAGE_SIZE])).toBe("p2-0");
    expect(result.current.hasMore).toBe(false);
  });
});

describe("collection mutations", () => {
  it("useCreateCollection posts the name and invalidates the list", async () => {
    listPostMock.mockResolvedValue(apiOk(COLLECTION));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useCreateCollection(), { wrapper: createWrapper(queryClient) });
    const created = await result.current.mutateAsync("Sci-Fi");

    expect(listPostMock).toHaveBeenCalledWith({ name: "Sci-Fi" });
    expect(created).toEqual(COLLECTION);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.all });
  });

  it("useUpdateCollection puts the id + name and invalidates list and detail", async () => {
    updatePutMock.mockResolvedValue(apiOk(COLLECTION));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useUpdateCollection(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ id: "col-1", name: "Renamed" });

    expect(updatePutMock).toHaveBeenCalledWith("col-1", { name: "Renamed" });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.detail("col-1") });
  });

  it("useDeleteCollection deletes and removes the detail/items queries", async () => {
    deleteMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(collectionKeys.detail("col-1"), COLLECTION);
    queryClient.setQueryData(collectionKeys.items("col-1"), { items: [], total: 0, offset: 0, limit: PAGE_SIZE });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const removeSpy = vi.spyOn(queryClient, "removeQueries");

    const { result } = renderHook(() => useDeleteCollection(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync("col-1");

    expect(deleteMock).toHaveBeenCalledWith("col-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.all });
    expect(removeSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.detail("col-1") });
    expect(removeSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.items("col-1") });
  });

  it("useAddToCollection posts the item and invalidates list, items, and detail", async () => {
    itemsPostMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useAddToCollection(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ collectionId: "col-1", media_item_id: "item-1" });

    expect(itemsPostMock).toHaveBeenCalledWith("col-1", { media_item_id: "item-1", show_id: undefined });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.items("col-1") });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.detail("col-1") });
  });

  it("useRemoveFromCollection deletes the item and invalidates list, items, and detail", async () => {
    itemsDeleteMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useRemoveFromCollection(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ collectionId: "col-1", media_item_id: "item-1" });

    expect(itemsDeleteMock).toHaveBeenCalledWith("col-1", "item-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.items("col-1") });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.detail("col-1") });
  });

  it("useReorderCollectionItems puts the order and invalidates items", async () => {
    orderPutMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const order = [
      { media_item_id: "item-1", position: 0 },
      { media_item_id: "item-2", position: 1 },
    ];

    const { result } = renderHook(() => useReorderCollectionItems(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync({ collectionId: "col-1", order });

    expect(orderPutMock).toHaveBeenCalledWith("col-1", { order });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: collectionKeys.items("col-1") });
  });
});
