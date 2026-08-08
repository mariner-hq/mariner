import { beforeEach, describe, expect, it, vi } from "vitest";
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
import { client } from "@/lib/client";
import { apiOk } from "@/test/api";

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: { get: vi.fn() },
      items: { get: vi.fn() },
    },
    favorites: { list: { get: vi.fn() } },
    playback: { continue_watching: { get: vi.fn() } },
  },
}));

const listGetMock = vi.mocked(client.libraries.list.get);
const itemsGetMock = vi.mocked(client.libraries.items.get);
const favoritesMock = vi.mocked(client.favorites.list.get);
const continueWatchingMock = vi.mocked(client.playback.continue_watching.get);

const LIBRARY = {
  id: "lib-1",
  name: "Movies",
  type: "movie",
  path: "/media/movies",
  last_scan_at: null,
  scan_status: "idle",
  item_count: 2,
  created_at: 0,
  updated_at: 0,
};

function item(id: string, title: string, updated_at: number) {
  return {
    id,
    library_id: "lib-1",
    path: "/media/movies/movie.mkv",
    title,
    updated_at,
    size: 1,
    mtime: 0,
    missing_since: null,
    created_at: 0,
    has_overrides: false,
    genres: [],
    cast: [],
    crew: [],
    favorited: false,
  };
}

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
    const favorites = [item("i1", "Fav", 2)];
    favoritesMock.mockResolvedValue(apiOk({ items: favorites, total: 1, offset: 0, limit: 20 }));

    const { result } = renderHookWithProvider(() => useFavorites());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(favorites);
  });

  it("useContinueWatching returns the API's in-progress items", async () => {
    const watching = [item("i1", "Halfway", 3)];
    continueWatchingMock.mockResolvedValue(apiOk(watching));

    const { result } = renderHookWithProvider(() => useContinueWatching());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(watching);
  });

  it("useLatestAdditions merges per-library recently-added items newest first", async () => {
    listGetMock.mockResolvedValue(apiOk([LIBRARY]));
    const older = item("i-old", "Older", 10);
    const newer = item("i-new", "Newer", 20);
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
