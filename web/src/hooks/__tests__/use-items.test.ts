import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary, makeItem, makeMovieEntry, makePerson, makeShow, makeTvEntry } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { entryId, entryTitle } from "@/lib/library-item";
import {
  useContinueWatching,
  useFavorites,
  useItem,
  useItemsForLibrary,
  useLatestAdditions,
  useProgressMap,
  useRelatedItems,
  useRelatedShows,
  useResumeRow,
  useSearchResults,
  useSeason,
  useSeasonItems,
  useShow,
  useShowsForLibrary,
  useTechnicalInfo,
  useToggleFavorite,
} from "@/hooks/use-items";
import { apiOk } from "@/test/api";
import { itemKeys, libraryKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";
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
const itemGetMock = mocks("items.getById.get");
const favoritePutMock = mocks("favorites.update.put");
const favoriteDeleteMock = mocks("favorites.deleteById.delete");
const showGetMock = mocks("shows.getById.get");
const seasonGetMock = mocks("shows.seasons.getById.get");
const seasonItemsMock = mocks("shows.seasons.items.get");
const showsListMock = mocks("shows.list.get");
const technicalInfoMock = mocks("items.technical_info.get");
const genreItemsMock = mocks("genres.items.get");
const showsForLibraryMock = mocks("libraries.shows.get");
const searchGetMock = mocks("search.list.get");

type ItemResponse = components["schemas"]["ItemResponse"];

/** A QueryClient shared across hooks and inspected directly — the useQuery
 *  observer doesn't re-render on setQueryData in this stack, so optimistic
 *  writes are asserted against the cache itself. */
function sharedClient() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  return { queryClient, wrapper };
}

const LIBRARY = makeLibrary({ item_count: 2 });
const ITEMS_PER_PAGE = 20;

beforeEach(() => {
  listGetMock.mockReset();
  itemsGetMock.mockReset();
  favoritesMock.mockReset();
  continueWatchingMock.mockReset();
  itemGetMock.mockReset();
  favoritePutMock.mockReset();
  favoriteDeleteMock.mockReset();
  showGetMock.mockReset();
  seasonGetMock.mockReset();
  seasonItemsMock.mockReset();
  showsListMock.mockReset();
  technicalInfoMock.mockReset();
  genreItemsMock.mockReset();
  showsForLibraryMock.mockReset();
  searchGetMock.mockReset();
});

describe("useItem (API-backed, M2)", () => {
  it("fetches item by id from the API", async () => {
    const item = makeItem({ id: "item-1", title: "Test Item" });
    itemGetMock.mockResolvedValue(apiOk(item));

    const { result } = renderHookWithProvider(() => useItem("item-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(item);
    expect(itemGetMock).toHaveBeenCalledWith("item-1");
  });

  it("returns loading state while the fetch is in flight", () => {
    itemGetMock.mockReturnValue(new Promise(() => {}));

    const { result } = renderHookWithProvider(() => useItem("item-1"));

    expect(result.current.isLoading).toBe(true);
    expect(result.current.data).toBeUndefined();
  });

  it("surfaces a 404 as an error with no data", async () => {
    itemGetMock.mockRejectedValue({ code: "not_found", message: "Not found" });

    const { result } = renderHookWithProvider(() => useItem("item-1"));

    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    expect(result.current.data).toBeUndefined();
  });

  it("is disabled when id is empty string", () => {
    const { result } = renderHookWithProvider(() => useItem(""));

    expect(result.current.fetchStatus).toBe("idle");
    expect(itemGetMock).not.toHaveBeenCalled();
  });
});

describe("useShow / useSeasonItems / useTechnicalInfo / useRelatedItems (TV + probe, M2)", () => {
  const SHOW = {
    id: "show-1",
    library_id: "lib-tv",
    title: "Example Title",
    year: 2015,
    created_at: 1,
    updated_at: 1,
  };
  const SEASONS = [
    { id: "season-1", show_id: "show-1", season_number: 1, created_at: 1, updated_at: 1 },
    { id: "season-2", show_id: "show-1", season_number: 2, created_at: 1, updated_at: 1 },
  ];

  it("useShow fetches a show with its seasons", async () => {
    showGetMock.mockResolvedValue(apiOk({ show: SHOW, seasons: SEASONS }));

    const { result } = renderHookWithProvider(() => useShow("show-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.show.title).toBe("Example Title");
    expect(result.current.data?.seasons).toHaveLength(2);
    expect(showGetMock).toHaveBeenCalledWith("show-1");
  });

  it("useSeason fetches a season with its parent show", async () => {
    seasonGetMock.mockResolvedValue(
      apiOk({ season: SEASONS[0], show: { id: "show-1", title: "Example Title" } }),
    );

    const { result } = renderHookWithProvider(() => useSeason("season-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.season.season_number).toBe(1);
    expect(result.current.data?.show.title).toBe("Example Title");
    expect(seasonGetMock).toHaveBeenCalledWith("season-1");
  });

  it("useSeasonItems fetches the episodes of a season", async () => {
    const episodes = [makeItem({ id: "ep-1", title: "Pilot", episode_number: 1 })];
    seasonItemsMock.mockResolvedValue(apiOk({ items: episodes, total: 1, offset: 0, limit: 100 }));

    const { result } = renderHookWithProvider(() => useSeasonItems("season-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.items[0].title).toBe("Pilot");
    expect(seasonItemsMock).toHaveBeenCalledWith("season-1", { limit: 100 });
  });

  it("useTechnicalInfo surfaces the probed summary", async () => {
    technicalInfoMock.mockResolvedValue(
      apiOk({
        summary: { container: "mkv", video_codec: "h264", audio_codec: "aac", resolution_width: 1920, resolution_height: 1080, duration_seconds: 7500, created_at: 1, updated_at: 1 },
        audio_tracks: [],
        subtitle_tracks: [],
      }),
    );

    const { result } = renderHookWithProvider(() => useTechnicalInfo("item-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.summary?.container).toBe("mkv");
  });

  it("useTechnicalInfo resolves a null summary for an unprobed item", async () => {
    technicalInfoMock.mockResolvedValue(apiOk({ summary: null, audio_tracks: [], subtitle_tracks: [] }));

    const { result } = renderHookWithProvider(() => useTechnicalInfo("item-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.summary).toBeNull();
  });

  it("useRelatedItems returns same-genre items excluding the item itself", async () => {
    const item = makeItem({ id: "item-1", genres: [{ id: "g-1", name: "action" }] });
    const others = [
      makeMovieEntry({ id: "item-2", title: "Related" }),
      makeMovieEntry({ id: "item-1", title: "Self" }),
    ];
    genreItemsMock.mockResolvedValue(apiOk({ items: others, total: 2, offset: 0, limit: 24 }));

    const { result } = renderHookWithProvider(() => useRelatedItems(item));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.related.map((entry) => entry.item.id)).toEqual(["item-2"]);
    expect(genreItemsMock).toHaveBeenCalledWith("g-1", { limit: 24 });
  });

  it("useRelatedItems is disabled for an item without genres", () => {
    const item = makeItem({ id: "item-1", genres: [] });

    const { result } = renderHookWithProvider(() => useRelatedItems(item));

    expect(result.current.related).toEqual([]);
    expect(genreItemsMock).not.toHaveBeenCalled();
  });

  it("useRelatedItems returns nothing for an episode — the page recommends shows", () => {
    const item = makeItem({ id: "ep-1", season_id: "season-1" });

    const { result } = renderHookWithProvider(() => useRelatedItems(item));

    expect(result.current.related).toEqual([]);
    expect(genreItemsMock).not.toHaveBeenCalled();
  });

  it("useRelatedShows returns other shows in the library, excluding the current one", async () => {
    showsListMock.mockResolvedValue(
      apiOk([
        { id: "show-2", library_id: "lib-tv", title: "Other", created_at: 1, updated_at: 1 },
        { id: "show-1", library_id: "lib-tv", title: "Self", created_at: 1, updated_at: 1 },
      ]),
    );

    const { result } = renderHookWithProvider(() => useRelatedShows("lib-tv", "show-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.related.map((entry) => entry.id)).toEqual(["show-2"]);
    // One past the row cap so excluding the current show still fills the row.
    expect(showsListMock).toHaveBeenCalledWith({ library_id: "lib-tv", limit: 21 });
  });
});

describe("useToggleFavorite", () => {
  it("calls PUT /favorites/{itemId} when toggling to favorited", async () => {
    favoritePutMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => useToggleFavorite("item-1"));

    await act(async () => {
      result.current.mutate({ favorited: false });
    });

    expect(favoritePutMock).toHaveBeenCalledWith("item-1");
    expect(favoriteDeleteMock).not.toHaveBeenCalled();
  });

  it("calls DELETE /favorites/{itemId} when toggling to unfavorited", async () => {
    favoriteDeleteMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => useToggleFavorite("item-1"));

    await act(async () => {
      result.current.mutate({ favorited: true });
    });

    expect(favoriteDeleteMock).toHaveBeenCalledWith("item-1");
    expect(favoritePutMock).not.toHaveBeenCalled();
  });

  it("optimistically flips favorited in the detail cache", async () => {
    const item = makeItem({ id: "item-1", favorited: false });
    itemGetMock.mockResolvedValue(apiOk(item));
    // Keep the mutation pending — only the optimistic cache state is asserted.
    favoritePutMock.mockReturnValue(new Promise(() => {}));

    const { queryClient, wrapper } = sharedClient();
    const { result: itemResult } = renderHook(() => useItem("item-1"), { wrapper });
    await vi.waitFor(() => expect(itemResult.current.isSuccess).toBe(true));

    const { result } = renderHook(() => useToggleFavorite("item-1"), { wrapper });

    await act(async () => {
      result.current.mutate({ favorited: false });
    });

    await vi.waitFor(() => {
      expect(queryClient.getQueryData<ItemResponse>(itemKeys.detail("item-1"))?.favorited).toBe(true);
    });
  });

  it("reverts the optimistic update when the mutation fails", async () => {
    const item = makeItem({ id: "item-1", favorited: false });
    itemGetMock.mockResolvedValue(apiOk(item));
    favoritePutMock.mockRejectedValue(new Error("Network error"));

    const { queryClient, wrapper } = sharedClient();
    const { result: itemResult } = renderHook(() => useItem("item-1"), { wrapper });
    await vi.waitFor(() => expect(itemResult.current.isSuccess).toBe(true));

    const { result } = renderHook(() => useToggleFavorite("item-1"), { wrapper });

    await act(async () => {
      result.current.mutate({ favorited: false });
    });

    // The mutation rejects → onError rolls the cache back to the snapshot.
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    expect(queryClient.getQueryData<ItemResponse>(itemKeys.detail("item-1"))?.favorited).toBe(false);
  });
});

describe("useShowsForLibrary", () => {
  it("refetches when library keys are invalidated (scan-completion contract)", async () => {
    const shows = [
      { id: "show-1", library_id: "lib-tv", title: "Example Title", created_at: 1, updated_at: 1 },
    ];
    showsForLibraryMock.mockResolvedValue(apiOk({ shows, total: 1, offset: 0, limit: ITEMS_PER_PAGE }));

    const { queryClient, wrapper } = sharedClient();
    const { result } = renderHook(() => useShowsForLibrary("lib-tv", "recent"), { wrapper });
    await vi.waitFor(() => expect(result.current.entries).toHaveLength(1));
    const callsAfterFirstFetch = showsForLibraryMock.mock.calls.length;

    // What scan completion does (use-scan invalidates libraryKeys.all). The
    // shows grid must live under the `libraries` prefix so it refetches — a
    // key on a different root silently goes stale after a scan.
    await act(async () => {
      await queryClient.invalidateQueries({ queryKey: libraryKeys.all });
    });

    await vi.waitFor(() => {
      expect(showsForLibraryMock.mock.calls.length).toBeGreaterThan(callsAfterFirstFetch);
    });
    expect(showsForLibraryMock).toHaveBeenCalledWith("lib-tv", { sort: "added", limit: ITEMS_PER_PAGE, offset: 0 });
  });
});

describe("useSearchResults (API-backed, M3+M4)", () => {
  it("fetches search results from the API without a type filter", async () => {
    const items = [
      makeMovieEntry({ id: "item-1", title: "Example Title" }),
      makeMovieEntry({ id: "item-2", title: "Matrix Reloaded" }),
    ];
    searchGetMock.mockResolvedValue(apiOk({ items, total: 2, offset: 0, limit: 20, people: [] }));

    const { wrapper } = sharedClient();
    const { result } = renderHook(() => useSearchResults("matrix"), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.items).toEqual(items);
    expect(result.current.total).toBe(2);
    // One request per query — tabs filter client-side, so no `type` is sent.
    expect(searchGetMock).toHaveBeenCalledWith({ q: "matrix", limit: 20, offset: 0 });
  });

  it("is disabled (does not fetch) when the query is empty", () => {
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => useSearchResults(""), { wrapper });

    expect(result.current.isLoading).toBe(false);
    expect(result.current.data).toBeUndefined();
    expect(searchGetMock).not.toHaveBeenCalled();
  });

  it("refetches when the query changes", async () => {
    searchGetMock
      .mockResolvedValueOnce(apiOk({ items: [makeMovieEntry({ id: "a" })], total: 1, offset: 0, limit: 20, people: [] }))
      .mockResolvedValueOnce(apiOk({ items: [makeMovieEntry({ id: "b" })], total: 1, offset: 0, limit: 20, people: [] }));

    const { wrapper } = sharedClient();
    const { result, rerender } = renderHook(
      ({ query }: { query: string }) => useSearchResults(query),
      { wrapper, initialProps: { query: "first" } },
    );
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(entryId(result.current.items[0])).toBe("a");

    rerender({ query: "second" });
    await waitFor(() => expect(entryId(result.current.items[0])).toBe("b"));
  });

  it("exposes the capped people list from the response", async () => {
    const people = [makePerson({ id: "p1", name: "Ahmed Hassan", credit_count: 3 })];
    searchGetMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20, people }));

    const { wrapper } = sharedClient();
    const { result } = renderHook(() => useSearchResults("ahmed"), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.people).toEqual(people);
  });

  it("surfaces shows in the items list alongside items", async () => {
    const show = makeTvEntry({ show: makeShow({ id: "show-1", title: "Example Title" }) });
    const movie = makeMovieEntry({ id: "item-1", title: "Example Title" });
    searchGetMock.mockResolvedValue(apiOk({ items: [show, movie], total: 2, offset: 0, limit: 20, people: [] }));

    const { wrapper } = sharedClient();
    const { result } = renderHook(() => useSearchResults("ahmed"), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.items).toEqual([show, movie]);
  });

  it("loadMore appends the next page and keeps the people list", async () => {
    const page1 = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeMovieEntry({ id: `p1-${i}` }));
    const page2 = [makeMovieEntry({ id: "p2-0" })];
    const people = [makePerson({ id: "p1", name: "Ahmed Hassan" })];

    searchGetMock
      .mockResolvedValueOnce(
        apiOk({ items: page1, total: ITEMS_PER_PAGE + 1, offset: 0, limit: ITEMS_PER_PAGE, people }),
      )
      .mockResolvedValueOnce(
        apiOk({ items: page2, total: ITEMS_PER_PAGE + 1, offset: ITEMS_PER_PAGE, limit: ITEMS_PER_PAGE, people }),
      );

    const { wrapper } = sharedClient();
    const { result } = renderHook(() => useSearchResults("matrix"), { wrapper });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items).toHaveLength(ITEMS_PER_PAGE);
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await waitFor(() => expect(result.current.items).toHaveLength(ITEMS_PER_PAGE + 1));
    expect(searchGetMock).toHaveBeenLastCalledWith({
      q: "matrix",
      limit: ITEMS_PER_PAGE,
      offset: ITEMS_PER_PAGE,
    });
    expect(result.current.people).toEqual(people);
  });
});

describe("useProgressMap (derived from continue-watching cache, M3)", () => {
  it("derives progress fractions from cached continue-watching data", () => {
    const { queryClient, wrapper } = sharedClient();
    queryClient.setQueryData(itemKeys.continueWatching, [
      makeItem({ id: "item-1", position_seconds: 45, duration_seconds: 100 }),
      makeItem({ id: "item-2", position_seconds: 60, duration_seconds: 120 }),
    ]);

    const { result } = renderHook(() => useProgressMap(), { wrapper });
    expect(result.current).toEqual({ "item-1": 0.45, "item-2": 0.5 });
  });

  it("returns an empty map when continue-watching is not cached", () => {
    const { wrapper } = sharedClient();
    const { result } = renderHook(() => useProgressMap(), { wrapper });
    expect(result.current).toEqual({});
  });

  it("skips items without valid position/duration fields", () => {
    const { queryClient, wrapper } = sharedClient();
    queryClient.setQueryData(itemKeys.continueWatching, [
      makeItem({ id: "item-1", position_seconds: 45, duration_seconds: 100 }),
      // Missing position_seconds.
      makeItem({ id: "item-2", duration_seconds: 120 }),
      // duration_seconds = 0 (division by zero).
      makeItem({ id: "item-3", position_seconds: 10, duration_seconds: 0 }),
      // No playback fields at all.
      makeItem({ id: "item-4" }),
    ]);

    const { result } = renderHook(() => useProgressMap(), { wrapper });
    expect(result.current).toEqual({ "item-1": 0.45 });
  });

  it("caps the progress fraction at 1.0 when position exceeds duration", () => {
    const { queryClient, wrapper } = sharedClient();
    queryClient.setQueryData(itemKeys.continueWatching, [
      makeItem({ id: "item-1", position_seconds: 150, duration_seconds: 100 }),
    ]);

    const { result } = renderHook(() => useProgressMap(), { wrapper });
    expect(result.current).toEqual({ "item-1": 1 });
  });

  it("re-renders when the continue-watching cache updates", () => {
    const { queryClient, wrapper } = sharedClient();
    const { result } = renderHook(() => useProgressMap(), { wrapper });
    expect(result.current).toEqual({});

    act(() => {
      queryClient.setQueryData(itemKeys.continueWatching, [
        makeItem({ id: "item-1", position_seconds: 45, duration_seconds: 100 }),
      ]);
    });

    expect(result.current).toEqual({ "item-1": 0.45 });
  });
});

describe("useResumeRow (continue-watching launch hint source)", () => {
  it("returns the row's raw position and duration for a resumable item", () => {
    const { queryClient, wrapper } = sharedClient();
    queryClient.setQueryData(itemKeys.continueWatching, [
      makeItem({ id: "item-1", position_seconds: 754, duration_seconds: 2_590 }),
    ]);

    const { result } = renderHook(() => useResumeRow("item-1"), { wrapper });
    expect(result.current).toEqual({ positionSeconds: 754, durationSeconds: 2_590 });
  });

  it("returns null when the item has no row or a non-positive position", () => {
    const { queryClient, wrapper } = sharedClient();
    queryClient.setQueryData(itemKeys.continueWatching, [
      makeItem({ id: "item-1", position_seconds: 0, duration_seconds: 2_590 }),
      makeItem({ id: "item-2", position_seconds: 754, duration_seconds: 2_590 }),
    ]);

    const { result: none } = renderHook(() => useResumeRow("item-unknown"), { wrapper });
    expect(none.current).toBeNull();
    const { result: zero } = renderHook(() => useResumeRow("item-1"), { wrapper });
    expect(zero.current).toBeNull();
    const { result: ok } = renderHook(() => useResumeRow("item-2"), { wrapper });
    expect(ok.current).not.toBeNull();
  });
});

describe("useItemsForLibrary (API-backed, M1)", () => {
  const LIB_ID = "lib-1";

  it("fetches items for a real library id", async () => {
    const items = [makeMovieEntry({ id: "a" }), makeMovieEntry({ id: "b" })];
    itemsGetMock.mockResolvedValue(apiOk({ items, limit: ITEMS_PER_PAGE, offset: 0, total: 2 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.items).toHaveLength(2);
    expect(entryId(result.current.items[0])).toBe("a");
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
    const items = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeMovieEntry({ id: `item-${i}` }));
    itemsGetMock.mockResolvedValue(apiOk({ items, limit: ITEMS_PER_PAGE, offset: 0, total: 45 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.hasMore).toBe(true);
  });

  it("loadMore appends next page items", async () => {
    const page1 = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeMovieEntry({ id: `p1-${i}` }));
    const page2 = [makeMovieEntry({ id: "p2-0" }), makeMovieEntry({ id: "p2-1" })];

    itemsGetMock
      .mockResolvedValueOnce(apiOk({ items: page1, limit: ITEMS_PER_PAGE, offset: 0, total: ITEMS_PER_PAGE + 2 }))
      .mockResolvedValueOnce(apiOk({ items: page2, limit: ITEMS_PER_PAGE, offset: ITEMS_PER_PAGE, total: ITEMS_PER_PAGE + 2 }));

    const { result } = renderHookWithProvider(() => useItemsForLibrary(LIB_ID, "recent"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items).toHaveLength(ITEMS_PER_PAGE);
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await vi.waitFor(() => expect(result.current.items).toHaveLength(ITEMS_PER_PAGE + 2));
    expect(entryId(result.current.items[ITEMS_PER_PAGE])).toBe("p2-0");
    expect(result.current.hasMore).toBe(false);
  });

  it("resets items when sort changes", async () => {
    const recentItems = [makeMovieEntry({ id: "recent-1" })];
    const titleItems = [makeMovieEntry({ id: "title-1" })];

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: recentItems, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));

    const { result, rerender } = renderHookWithProvider(
      ({ sort }: { sort: SortMode }) => useItemsForLibrary(LIB_ID, sort),
      { sort: "recent" as SortMode },
    );

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(entryId(result.current.items[0])).toBe("recent-1");

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: titleItems, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));
    rerender({ sort: "title" as SortMode });

    await vi.waitFor(() => expect(entryId(result.current.items[0])).toBe("title-1"));
    expect(result.current.items).toHaveLength(1);
  });

  it("resets items when libraryId changes", async () => {
    const lib1Items = [makeMovieEntry({ id: "lib1-item" })];
    const lib2Items = [makeMovieEntry({ id: "lib2-item" })];

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: lib1Items, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));

    const { result, rerender } = renderHookWithProvider(
      ({ libId }: { libId: string }) => useItemsForLibrary(libId, "recent"),
      { libId: "lib-1" },
    );

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(entryId(result.current.items[0])).toBe("lib1-item");

    itemsGetMock.mockResolvedValueOnce(apiOk({ items: lib2Items, limit: ITEMS_PER_PAGE, offset: 0, total: 1 }));
    rerender({ libId: "lib-2" });

    await vi.waitFor(() => expect(entryId(result.current.items[0])).toBe("lib2-item"));
    expect(result.current.items).toHaveLength(1);
  });
});

describe("use-item hooks (API-backed home rows)", () => {
  it("useFavorites fetches the first page of favorites", async () => {
    const favorites = [makeItem({ id: "i1", title: "Fav", updated_at: 2 })];
    favoritesMock.mockResolvedValue(apiOk({ items: favorites, total: 1, offset: 0, limit: ITEMS_PER_PAGE }));

    const { result } = renderHookWithProvider(() => useFavorites());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items).toEqual(favorites);
    expect(result.current.total).toBe(1);
    expect(result.current.hasMore).toBe(false);
    expect(favoritesMock).toHaveBeenCalledWith({ limit: ITEMS_PER_PAGE, offset: 0 });
  });

  it("useFavorites loadMore appends the next page", async () => {
    const page1 = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeItem({ id: `p1-${i}`, updated_at: i }));
    const page2 = [makeItem({ id: "p2-0", updated_at: 99 })];
    favoritesMock
      .mockResolvedValueOnce(apiOk({ items: page1, total: ITEMS_PER_PAGE + 1, offset: 0, limit: ITEMS_PER_PAGE }))
      .mockResolvedValueOnce(apiOk({ items: page2, total: ITEMS_PER_PAGE + 1, offset: ITEMS_PER_PAGE, limit: ITEMS_PER_PAGE }));

    const { result } = renderHookWithProvider(() => useFavorites());
    await vi.waitFor(() => expect(result.current.items).toHaveLength(ITEMS_PER_PAGE));
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await vi.waitFor(() => expect(result.current.items).toHaveLength(ITEMS_PER_PAGE + 1));
    expect(result.current.items[ITEMS_PER_PAGE].id).toBe("p2-0");
    expect(result.current.hasMore).toBe(false);
    expect(favoritesMock).toHaveBeenLastCalledWith({ limit: ITEMS_PER_PAGE, offset: ITEMS_PER_PAGE });
  });

  it("useContinueWatching returns the API's in-progress items", async () => {
    const watching = [makeItem({ id: "i1", title: "Halfway", updated_at: 3 })];
    continueWatchingMock.mockResolvedValue(apiOk(watching));

    const { result } = renderHookWithProvider(() => useContinueWatching());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(watching);
  });

  it("useLatestAdditions merges per-library recently-added entries newest first", async () => {
    listGetMock.mockResolvedValue(apiOk([LIBRARY]));
    const older = makeMovieEntry({ id: "i-old", title: "Older", updated_at: 10 });
    const newer = makeMovieEntry({ id: "i-new", title: "Newer", updated_at: 20 });
    itemsGetMock.mockResolvedValue(apiOk({ items: [newer, older], total: 2, offset: 0, limit: 8 }));

    const { result } = renderHookWithProvider(() => useLatestAdditions());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(itemsGetMock).toHaveBeenCalledWith("lib-1", { sort: "added", limit: 8 });
    const titles = (result.current.data ?? []).map(entryTitle);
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
    const items = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeMovieEntry({ id: `item-${i}` }));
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
