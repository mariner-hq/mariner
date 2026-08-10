import { beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary, makeItem } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import {
  useContinueWatching,
  useFavorites,
  useItem,
  useItemsForLibrary,
  useLatestAdditions,
  useProgressMap,
  useSearchResults,
} from "@/hooks/use-items";
import { apiOk } from "@/test/api";
import type { SortMode } from "@/lib/constants";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("libraries.list.get");
const itemsGetMock = mocks("libraries.items.get");
const favoritesMock = mocks("favorites.list.get");
const continueWatchingMock = mocks("playback.continue_watching.get");

const LIBRARY = makeLibrary({ item_count: 2 });
const ITEMS_PER_PAGE = 20;

beforeEach(() => {
  listGetMock.mockReset();
  itemsGetMock.mockReset();
  favoritesMock.mockReset();
  continueWatchingMock.mockReset();
});

describe("use-item hooks (mock-backed browse paths)", () => {
  it("useItem resolves the fixture for an id", () => {
    const { result } = renderHookWithProvider(() => useItem("item-example_title"));
    expect(result.current.data?.id).toBe("item-example_title");
  });

  it("useSearchResults filters by query and media type", () => {
    const { result } = renderHookWithProvider(() => useSearchResults("silent", "movie"));
    const items = result.current.data ?? [];
    expect(items.some((entry) => entry.title?.toLowerCase().includes("silent"))).toBe(true);
  });

  it("useProgressMap returns fixture progress (real per-item fetch lands with the player swap)", () => {
    const { result } = renderHookWithProvider(() => useProgressMap());
    expect(Object.keys(result.current.data ?? {}).length).toBeGreaterThan(0);
  });
});

describe("useItemsForLibrary (API-backed, M1)", () => {
  const LIB_ID = "lib-1";

  it("fetches items for a real library id", async () => {
    const items = [makeItem({ id: "a" }), makeItem({ id: "b" })];
    itemsGetMock.mockResolvedValue(apiOk({ items, limit: ITEMS_PER_PAGE, offset: 0, total: 2 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.items).toHaveLength(2);
    expect(result.current.items[0].id).toBe("a");
    expect(result.current.total).toBe(2);
    expect(result.current.hasMore).toBe(false);
  });

  it("returns empty array when library has no items", async () => {
    itemsGetMock.mockResolvedValue(apiOk({ items: [], limit: ITEMS_PER_PAGE, offset: 0, total: 0 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.items).toEqual([]);
    expect(result.current.total).toBe(0);
    expect(result.current.hasMore).toBe(false);
  });

  it("is disabled when libraryId is empty string", () => {
    const { result } = renderHookWithProvider(() => useItemsForLibrary("", "recent"));

    expect(result.current.fetchStatus).toBe("idle");
    expect(itemsGetMock).not.toHaveBeenCalled();
  });

  it.each([
    ["recent", "added"],
    ["title", "title"],
    ["year", "year"],
  ] as const)("maps sort %s → %s API param", async (frontend, apiSort) => {
    itemsGetMock.mockResolvedValue(apiOk({ items: [], limit: ITEMS_PER_PAGE, offset: 0, total: 0 }));

    renderHookWithProvider(() => useItemsForLibrary(LIB_ID, frontend));

    await vi.waitFor(() => {
      expect(itemsGetMock).toHaveBeenCalledWith(LIB_ID, expect.objectContaining({ sort: apiSort }));
    });
  });

  it("hasMore is true when more pages available", async () => {
    const items = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeItem({ id: `item-${i}` }));
    itemsGetMock.mockResolvedValue(apiOk({ items, limit: ITEMS_PER_PAGE, offset: 0, total: 45 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.hasMore).toBe(true);
  });

  it("loadMore appends next page items", async () => {
    const page1 = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeItem({ id: `p1-${i}` }));
    const page2 = [makeItem({ id: "p2-0" }), makeItem({ id: "p2-1" })];

    itemsGetMock
      .mockResolvedValueOnce(apiOk({ items: page1, limit: ITEMS_PER_PAGE, offset: 0, total: ITEMS_PER_PAGE + 2 }))
      .mockResolvedValueOnce(apiOk({ items: page2, limit: ITEMS_PER_PAGE, offset: ITEMS_PER_PAGE, total: ITEMS_PER_PAGE + 2 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items).toHaveLength(ITEMS_PER_PAGE);
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await vi.waitFor(() => expect(result.current.items).toHaveLength(ITEMS_PER_PAGE + 2));
    expect(result.current.items[ITEMS_PER_PAGE].id).toBe("p2-0");
    expect(result.current.hasMore).toBe(false);
  });

  it("resets items when sort changes", async () => {
    const recentItems = [makeItem({ id: "recent-1" })];
    const titleItems = [makeItem({ id: "title-1" })];

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: recentItems, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));

    const { result, rerender } = renderHookWithProvider(
      ({ sort }: { sort: SortMode }) => useItemsForLibrary(LIB_ID, sort),
      { sort: "recent" as SortMode },
    );

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items[0].id).toBe("recent-1");

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: titleItems, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));
    rerender({ sort: "title" as SortMode });

    await vi.waitFor(() => expect(result.current.items[0].id).toBe("title-1"));
    expect(result.current.items).toHaveLength(1);
  });

  it("resets items when libraryId changes", async () => {
    const lib1Items = [makeItem({ id: "lib1-item" })];
    const lib2Items = [makeItem({ id: "lib2-item" })];

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: lib1Items, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));

    const { result, rerender } = renderHookWithProvider(
      ({ libId }: { libId: string }) => useItemsForLibrary(libId, "recent"),
      { libId: "lib-1" },
    );

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items[0].id).toBe("lib1-item");

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: lib2Items, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));
    rerender({ libId: "lib-2" });

    await vi.waitFor(() => expect(result.current.items[0].id).toBe("lib2-item"));
    expect(result.current.items).toHaveLength(1);
  });
});

describe("use-item hooks (API-backed home rows)", () => {
  it("useFavorites returns the favorited items from the API", async () => {
    const favorites = [makeItem({ id: "i1", title: "Fav", updated_at: 2 })];
    favoritesMock.mockResolvedValue(apiOk({ items: favorites, total: 1, offset: 0, limit: 20 }));

    const { result } = renderHookWithProvider(() => useFavorites());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(favorites);
  });

  it("useContinueWatching returns the API's in-progress items", async () => {
    const watching = [makeItem({ id: "i1", title: "Halfway", updated_at: 3 })];
    continueWatchingMock.mockResolvedValue(apiOk(watching));

    const { result } = renderHookWithProvider(() => useContinueWatching());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(watching);
  });

  it("useLatestAdditions merges per-library recently-added items newest first", async () => {
    listGetMock.mockResolvedValue(apiOk([LIBRARY]));
    const older = makeItem({ id: "i-old", title: "Older", updated_at: 10 });
    const newer = makeItem({ id: "i-new", title: "Newer", updated_at: 20 });
    itemsGetMock.mockResolvedValue(apiOk({ items: [newer, older], total: 2, offset: 0, limit: 8 }));

    const { result } = renderHookWithProvider(() => useLatestAdditions());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(itemsGetMock).toHaveBeenCalledWith("lib-1", { sort: "added", limit: 8 });
    const titles = (result.current.data ?? []).map((entry) => entry.title);
    expect(titles).toEqual(["Newer", "Older"]);
  });

  it("useLatestAdditions surfaces an error when the libraries fetch fails", async () => {
    listGetMock.mockRejectedValue({ code: "internal", message: "database unavailable" });

    const { result } = renderHookWithProvider(() => useLatestAdditions());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    expect(result.current.data).toBeUndefined();
  });
});

describe("useItemsForLibrary — edge cases", () => {
  const LIB_ID = "lib-1";

  it("double loadMore click is a no-op while fetching", async () => {
    const items = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeItem({ id: `item-${i}` }));
    itemsGetMock.mockResolvedValue(apiOk({ items, limit: ITEMS_PER_PAGE, offset: 0, total: ITEMS_PER_PAGE + 10 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    // First click triggers fetch.
    act(() => result.current.loadMore());
    expect(result.current.isFetching).toBe(true);

    // Second click while still fetching — should be no-op.
    const callCount = itemsGetMock.mock.calls.length;
    act(() => result.current.loadMore());
    // No additional call beyond the first page + first loadMore.
    expect(itemsGetMock.mock.calls.length).toBe(callCount);
  });
});
