import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeMovieEntry } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import {
  useCreateSmartPlaylist,
  useDeleteSmartPlaylist,
  useSmartPlaylist,
  useSmartPlaylistItems,
  useSmartPlaylists,
  useSmartPlaylistPreview,
  useUpdateSmartPlaylist,
} from "@/hooks/use-smart-playlists";
import { smartPlaylistKeys } from "@/lib/query-keys";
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

const listGetMock = mocks("smart_playlists.list.get");
const listPostMock = mocks("smart_playlists.list.post");
const getByIdMock = mocks("smart_playlists.getById.get");
const itemsGetMock = mocks("smart_playlists.items.get");
const deleteMock = mocks("smart_playlists.deleteById.delete");
const updatePutMock = mocks("smart_playlists.update.put");

const PAGE_SIZE = 24;
const PLAYLIST = { id: "pl-1", name: "Sci-Fi", rules: null, sorts: null, created_at: 1, updated_at: 1 };

beforeEach(() => {
  listGetMock.mockReset();
  listPostMock.mockReset();
  getByIdMock.mockReset();
  itemsGetMock.mockReset();
  deleteMock.mockReset();
  updatePutMock.mockReset();
});

/** Wrapper exposing the QueryClient so cache behavior can be asserted. */
function createWrapper(queryClient: QueryClient) {
  return ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
}

describe("useSmartPlaylists", () => {
  it("fetches the playlist list", async () => {
    listGetMock.mockResolvedValue(apiOk([PLAYLIST]));

    const { result } = renderHookWithProvider(() => useSmartPlaylists());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual([PLAYLIST]);
  });
});

describe("useSmartPlaylist", () => {
  it("fetches a playlist by id", async () => {
    getByIdMock.mockResolvedValue(apiOk(PLAYLIST));

    const { result } = renderHookWithProvider(() => useSmartPlaylist("pl-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(PLAYLIST);
    expect(getByIdMock).toHaveBeenCalledWith("pl-1");
  });
});

describe("useSmartPlaylistItems", () => {
  it("fetches the first page of evaluated items", async () => {
    const items = [makeMovieEntry({ id: "item-1" })];
    itemsGetMock.mockResolvedValue(apiOk({ items, total: 1, offset: 0, limit: PAGE_SIZE }));

    const { result } = renderHookWithProvider(() => useSmartPlaylistItems("pl-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.items).toHaveLength(1);
    expect(result.current.total).toBe(1);
    expect(result.current.hasMore).toBe(false);
    expect(itemsGetMock).toHaveBeenCalledWith("pl-1", { limit: PAGE_SIZE, offset: 0 });
  });

  it("loadMore appends the next page", async () => {
    const page1 = Array.from({ length: PAGE_SIZE }, (_, i) => makeMovieEntry({ id: `p1-${i}` }));
    const page2 = [makeMovieEntry({ id: "p2-0" })];
    itemsGetMock
      .mockResolvedValueOnce(apiOk({ items: page1, total: PAGE_SIZE + 1, offset: 0, limit: PAGE_SIZE }))
      .mockResolvedValueOnce(apiOk({ items: page2, total: PAGE_SIZE + 1, offset: PAGE_SIZE, limit: PAGE_SIZE }));

    const { result } = renderHookWithProvider(() => useSmartPlaylistItems("pl-1"));
    await vi.waitFor(() => expect(result.current.items).toHaveLength(PAGE_SIZE));
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await vi.waitFor(() => expect(result.current.items).toHaveLength(PAGE_SIZE + 1));
    expect(entryId(result.current.items[PAGE_SIZE])).toBe("p2-0");
    expect(result.current.hasMore).toBe(false);
  });
});

describe("useCreateSmartPlaylist", () => {
  it("posts the payload and invalidates the list", async () => {
    listPostMock.mockResolvedValue(apiOk(PLAYLIST));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useCreateSmartPlaylist(), { wrapper: createWrapper(queryClient) });
    const payload = {
      name: "Sci-Fi",
      rules: { kind: "clause", field: "watched", operator: "eq", value: { type: "bool", value: false } },
      sorts: ["added_desc"],
    };
    const created = await result.current.mutateAsync(payload);

    expect(listPostMock).toHaveBeenCalledWith(payload);
    expect(created).toEqual(PLAYLIST);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: smartPlaylistKeys.all });
  });
});

describe("useUpdateSmartPlaylist", () => {
  it("PUTs the definition and invalidates the list, detail, and items", async () => {
    updatePutMock.mockResolvedValue(apiOk(PLAYLIST));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    const { result } = renderHook(() => useUpdateSmartPlaylist(), { wrapper: createWrapper(queryClient) });
    const updated = await result.current.mutateAsync({
      id: "pl-1",
      name: "Sci-Fi",
      rules: null,
      sorts: ["added_desc"],
    });

    expect(updatePutMock).toHaveBeenCalledWith("pl-1", {
      name: "Sci-Fi",
      rules: null,
      sorts: ["added_desc"],
    });
    expect(updated).toEqual(PLAYLIST);
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: smartPlaylistKeys.all });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: smartPlaylistKeys.detail("pl-1") });
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: smartPlaylistKeys.items("pl-1") });
  });
});

describe("useDeleteSmartPlaylist", () => {
  it("deletes and removes the detail/items queries", async () => {
    deleteMock.mockResolvedValue(apiOk(undefined));
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    queryClient.setQueryData(smartPlaylistKeys.detail("pl-1"), PLAYLIST);
    queryClient.setQueryData(smartPlaylistKeys.items("pl-1"), { items: [], total: 0, offset: 0, limit: PAGE_SIZE });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const removeSpy = vi.spyOn(queryClient, "removeQueries");

    const { result } = renderHook(() => useDeleteSmartPlaylist(), { wrapper: createWrapper(queryClient) });
    await result.current.mutateAsync("pl-1");

    expect(deleteMock).toHaveBeenCalledWith("pl-1");
    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: smartPlaylistKeys.all });
    expect(removeSpy).toHaveBeenCalledWith({ queryKey: smartPlaylistKeys.detail("pl-1") });
    expect(removeSpy).toHaveBeenCalledWith({ queryKey: smartPlaylistKeys.items("pl-1") });
  });
});

describe("useSmartPlaylistPreview", () => {
  it("posts the draft filter to the browse engine and returns the total", async () => {
    const browseMock = mocks("browse.list.post");
    browseMock.mockReset();
    browseMock.mockResolvedValue(apiOk({ items: [], total: 7, offset: 0, limit: 1 }));

    const filter = { kind: "clause", field: "watched", operator: "eq", value: { type: "bool", value: false } };
    const { result } = renderHookWithProvider(() => useSmartPlaylistPreview(filter, ["rating_desc"]));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toBe(7);
    expect(browseMock).toHaveBeenCalledWith({
      scope: { kind: "all" },
      filter,
      sorts: ["rating_desc"],
      offset: 0,
      limit: 1,
    });
  });
});
