import { beforeEach, describe, expect, it, vi } from "vitest";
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

  it("useItemsForLibrary returns only that library's items", () => {
    const { result } = renderHookWithProvider(() => useItemsForLibrary("lib-movies"));
    const items = result.current.data ?? [];
    expect(items.length).toBeGreaterThan(0);
    expect(items.every((entry) => entry.library_id === "lib-movies")).toBe(true);
  });

  it("useItemsForLibrary sorts by title when asked", () => {
    const { result } = renderHookWithProvider(() => useItemsForLibrary("lib-movies", "title"));
    const titles = (result.current.data ?? []).map((entry) => entry.title ?? "");
    const sorted = [...titles].sort((a, b) => a.localeCompare(b));
    expect(titles).toEqual(sorted);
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
