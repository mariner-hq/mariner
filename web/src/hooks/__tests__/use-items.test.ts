import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, renderHook, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { createElement, type ReactNode } from "react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { makeItem, makeMovieEntry, makeMusicEntry, makePerson, makeShow, makeTvEntry, makeUser } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { entryId } from "@/lib/library-item";
import { useApplyProviderMetadata } from "@/hooks/use-health";
import {
  nextProbePoll,
  useHomeFeed,
  useItem,
  useProgressMap,
  useRelatedItems,
  useRelatedShows,
  useResumeRow,
  useSearchResults,
  useSeason,
  useSeasonItems,
  useShow,
  useTechnicalInfo,
  useToggleFavorite,
} from "@/hooks/use-items";
import { apiOk } from "@/test/api";
import { browseKeys, itemKeys } from "@/lib/query-keys";
import type { components } from "@/types/api";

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
const homeMock = mocks("home.list.get");
const itemGetMock = mocks("items.getById.get");
const favoritePutMock = mocks("favorites.update.put");
const favoriteDeleteMock = mocks("favorites.deleteById.delete");
const showGetMock = mocks("shows.getById.get");
const seasonGetMock = mocks("shows.seasons.getById.get");
const seasonItemsMock = mocks("shows.seasons.items.get");
const showsListMock = mocks("shows.related.get");
const technicalInfoMock = mocks("items.technical_info.get");
const genreItemsMock = mocks("genres.items.get");
const relatedMock = mocks("items.related.get");
const applyMock = mocks("admin.metadata.apply.post");
const searchGetMock = mocks("search.list.get");

type ItemResponse = components["schemas"]["ItemResponse"];

/** A QueryClient inspected directly: the observer doesn't re-render on setQueryData in this stack, so optimistic writes are asserted against the cache. */
function sharedClient() {
  const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrapper = ({ children }: { children: ReactNode }) =>
    createElement(QueryClientProvider, { client: queryClient }, children);
  return { queryClient, wrapper };
}

const ITEMS_PER_PAGE = 20;

beforeEach(() => {
  listGetMock.mockReset();
  homeMock.mockReset();
  itemGetMock.mockReset();
  favoritePutMock.mockReset();
  favoriteDeleteMock.mockReset();
  showGetMock.mockReset();
  seasonGetMock.mockReset();
  seasonItemsMock.mockReset();
  showsListMock.mockReset();
  technicalInfoMock.mockReset();
  genreItemsMock.mockReset();
  relatedMock.mockReset();
  applyMock.mockReset();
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
        probe_state: "ok",
        probe_attempts: 0,
        audio_tracks: [],
        subtitle_tracks: [],
      }),
    );

    const { result } = renderHookWithProvider(() => useTechnicalInfo("item-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.summary?.container).toBe("mkv");
  });

  it("useTechnicalInfo resolves a null summary for an unprobed item", async () => {
    technicalInfoMock.mockResolvedValue(apiOk({ probe_state: "pending", probe_attempts: 0, summary: null, audio_tracks: [], subtitle_tracks: [] }));

    const { result } = renderHookWithProvider(() => useTechnicalInfo("item-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data?.summary).toBeNull();
  });

  it("keeps server order without genre tags and isolates movie and profile caches", async () => {
    const item = makeItem({ id: "item-1", genres: [] });
    const others = [
      makeMovieEntry({ id: "item-3", title: "Sequel" }),
      makeMovieEntry({ id: "item-2", title: "Action" }),
      makeMovieEntry({ id: "item-1", title: "Self" }),
    ];
    relatedMock.mockResolvedValueOnce(apiOk({ items: others, total: 3, offset: 0, limit: 20 }))
      .mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));
    const { wrapper } = sharedClient();
    const { result, rerender } = renderHook(
      ({ id, profile }) => useRelatedItems({ ...item, id }, "movie", profile),
      { wrapper, initialProps: { id: item.id, profile: makeUser().profile } },
    );

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.related.map((entry) => entry.item.id)).toEqual(["item-3", "item-2"]);
    expect(genreItemsMock).not.toHaveBeenCalled();
    rerender({ id: "other", profile: makeUser().profile });
    expect(result.current.related).toEqual([]);
    rerender({ id: item.id, profile: { ...makeUser().profile, max_content_rating: "G" } });
    expect(result.current.related).toEqual([]);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    rerender({ id: item.id, profile: { ...makeUser().profile, id: "kid", max_content_rating: "G" } });
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(relatedMock).toHaveBeenCalledTimes(4);
  });

  it("refreshes another movie's fresh rail when apply finishes after unmount", async () => {
    const { wrapper, queryClient } = sharedClient();
    queryClient.setDefaultOptions({ queries: { retry: false, staleTime: 30_000 } });
    const source = makeItem({ id: "source" });
    const profile = makeUser().profile;
    const useRail = () => useRelatedItems(source, "movie", profile);
    relatedMock.mockResolvedValueOnce(apiOk({
      items: [makeMovieEntry({ id: "corrected" })], total: 1, offset: 0, limit: 20,
    })).mockResolvedValueOnce(apiOk({ items: [], total: 0, offset: 0, limit: 20 }));
    const first = renderHook(useRail, { wrapper });
    await waitFor(() => expect(first.result.current.related).toHaveLength(1));
    first.unmount();
    let finish: () => void = () => { throw new Error("apply has not started"); };
    applyMock.mockImplementationOnce(() => new Promise((resolve) => {
      finish = () => resolve(apiOk(undefined));
    }));
    const apply = renderHook(useApplyProviderMetadata, { wrapper });
    const pending = apply.result.current.mutateAsync({
      itemId: "corrected", provider: "tmdb", providerId: "2",
    });
    await waitFor(() => expect(applyMock).toHaveBeenCalledOnce());
    apply.unmount();
    finish();
    await pending;
    const reopened = renderHook(useRail, { wrapper });
    await waitFor(() => expect(reopened.result.current.related).toEqual([]));
    expect(relatedMock).toHaveBeenCalledTimes(2);
  });

  it("keeps the genre shelf for music without requiring album links", async () => {
    const item = makeItem({ id: "track", genres: [{ id: "g-1", key: "pop", name: "Pop" }] });
    genreItemsMock.mockResolvedValue(apiOk({ items: [makeMusicEntry({ id: "next" })], total: 1, offset: 0, limit: 24 }));
    const { result } = renderHookWithProvider(() => useRelatedItems(item, "music", makeUser().profile));
    await waitFor(() => expect(result.current.related[0]?.item.id).toBe("next"));
    expect(relatedMock).not.toHaveBeenCalled();
  });

  it("useRelatedItems returns nothing for an episode — the page recommends shows", () => {
    const item = makeItem({ id: "ep-1", season_id: "season-1" });

    const { result } = renderHookWithProvider(() => useRelatedItems(item, "tv", makeUser().profile));

    expect(result.current.related).toEqual([]);
    expect(genreItemsMock).not.toHaveBeenCalled();
    expect(relatedMock).not.toHaveBeenCalled();
  });

  it("requests recommendations by series and excludes the source", async () => {
    showsListMock.mockResolvedValue(
      apiOk([
        { id: "show-2", library_id: "lib-tv", title: "Other", created_at: 1, updated_at: 1 },
        { id: "show-1", library_id: "lib-tv", title: "Self", created_at: 1, updated_at: 1 },
      ]),
    );

    const profile = makeUser().profile;
    const { result, rerender } = renderHookWithProvider(
      ({ id, ceiling }) => useRelatedShows(id, { ...profile, max_content_rating: ceiling }),
      { id: "show-1", ceiling: "PG" },
    );

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.related.map((entry) => entry.id)).toEqual(["show-2"]);
    expect(showsListMock).toHaveBeenCalledWith("show-1");
    showsListMock.mockResolvedValue(apiOk([]));
    rerender({ id: "show-1", ceiling: "G" });
    expect(result.current.related).toEqual([]);
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    rerender({ id: "show-2", ceiling: "G" });
    await waitFor(() => expect(showsListMock).toHaveBeenCalledWith("show-2"));
    expect(showsListMock).toHaveBeenCalledTimes(3);
  });
});

describe("useToggleFavorite", () => {
  it("rolls back a resolved 403 without waiting for a refetch", async () => {
    const { queryClient, wrapper } = sharedClient();
    const item = makeItem({ id: "item-1", favorited: false });
    queryClient.setQueryData(itemKeys.detail(item.id), item);
    const denied = { code: "forbidden", message: "Denied" };
    favoritePutMock.mockResolvedValue({ response: new Response(null, { status: 403 }), error: denied });
    const { result } = renderHook(() => useToggleFavorite(item.id), { wrapper });
    await expect(result.current.mutateAsync({ favorited: false })).rejects.toEqual(denied);
    expect(queryClient.getQueryData(itemKeys.detail(item.id))).toEqual(item);
  });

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

  it("invalidates the browse favorites scope so the grid cannot go stale", async () => {
    favoritePutMock.mockResolvedValue(apiOk(undefined));

    const { queryClient, wrapper } = sharedClient();
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");
    const { result } = renderHook(() => useToggleFavorite("item-1"), { wrapper });

    await act(async () => {
      result.current.mutate({ favorited: false });
    });

    await vi.waitFor(() => {
      expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: browseKeys.favoritesScope() });
    });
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

    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    expect(queryClient.getQueryData<ItemResponse>(itemKeys.detail("item-1"))?.favorited).toBe(false);
  });
});

describe("useSearchResults (API-backed, M3+M4)", () => {
  it("discards the last search page when a refresh reaches the end earlier", async () => {
    const first = { items: [makeMovieEntry({ id: "a" })], total: 2, offset: 0, limit: 1, people: [] };
    searchGetMock.mockResolvedValueOnce(apiOk(first))
      .mockResolvedValueOnce(apiOk({ ...first, offset: 1, items: [makeMovieEntry({ id: "b" })] }))
      .mockResolvedValueOnce(apiOk({ ...first, total: 1 }));
    const { result } = renderHookWithProvider(() => useSearchResults("shrink"));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toHaveLength(2));
    await act(async () => { await result.current.refetch(); });
    await waitFor(() => expect(result.current.items).toEqual(first.items));
    expect(result.current.hasMore).toBe(false);
    expect(searchGetMock).toHaveBeenCalledTimes(3);
  });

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
    expect(searchGetMock).toHaveBeenCalledWith({ q: "matrix", limit: 20, offset: 0 }, { signal: expect.any(AbortSignal) });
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
    }, { signal: expect.any(AbortSignal) });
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
      makeItem({ id: "item-2", duration_seconds: 120 }),
      // duration_seconds = 0 (division by zero).
      makeItem({ id: "item-3", position_seconds: 10, duration_seconds: 0 }),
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

describe("useResumeRow (continue-watching cache)", () => {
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


describe("use-item hooks (API-backed home rows)", () => {
  it("useHomeFeed fetches the whole feed in one request and mirrors continue-watching", async () => {
    const watching = [
      makeItem({ id: "i1", title: "Halfway", position_seconds: 45, duration_seconds: 100, updated_at: 3 }),
    ];
    const feed = { libraries: [], featured: [], continue_watching: watching, favorites: [], recently_added: [] };
    homeMock.mockResolvedValue(apiOk(feed));

    const { queryClient, wrapper } = sharedClient();
    const { result } = renderHook(() => useHomeFeed(), { wrapper });
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual(feed);
    expect(homeMock).toHaveBeenCalledTimes(1);
    // The feed is the only source of continue-watching; mirror it so progress maps and Resume hints work.
    expect(queryClient.getQueryData(itemKeys.continueWatching)).toEqual(watching);
  });

  it("useHomeFeed refreshes when a scan or terminal enrichment event arrives", async () => {
    const feed = { libraries: [], featured: [], continue_watching: [], favorites: [], recently_added: [] };
    homeMock.mockResolvedValue(apiOk(feed));
    FakeEventSource.instances = [];
    vi.stubGlobal("EventSource", FakeEventSource);
    try {
      const { result } = renderHookWithProvider(() => useHomeFeed());
      await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
      expect(homeMock).toHaveBeenCalledTimes(1);

      act(() => {
        FakeEventSource.instances[0].emit("enrichment.progress", { run_complete: false });
        FakeEventSource.instances[0].emit("scan.completed", { library_id: "lib-1" });
      });
      await vi.waitFor(() => expect(homeMock).toHaveBeenCalledTimes(2));

      act(() => {
        FakeEventSource.instances[0].emit("enrichment.progress", { run_complete: true });
      });
      await vi.waitFor(() => expect(homeMock).toHaveBeenCalledTimes(3));
    } finally {
      vi.unstubAllGlobals();
    }
  });

  it("useHomeFeed surfaces an error when the feed fails", async () => {
    homeMock.mockRejectedValue({ code: "internal", message: "database unavailable" });

    const { result } = renderHookWithProvider(() => useHomeFeed());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    expect(result.current.data).toBeUndefined();
  });
});

describe("nextProbePoll", () => {
  it("keeps the 2s cadence and stops at the 60s window", () => {
    const first = nextProbePoll(null, 1_000);
    expect(first).toEqual({ startedAt: 1_000, delay: 2_000 });

    const mid = nextProbePoll(first.startedAt, 1_000 + 58_000);
    expect(mid.delay).toBe(2_000);

    const spent = nextProbePoll(mid.startedAt, 1_000 + 60_000);
    expect(spent.delay).toBeNull();
  });

  it("starts a fresh window when the anchor is reset", () => {
    const restarted = nextProbePoll(null, 100_000);
    expect(restarted).toEqual({ startedAt: 100_000, delay: 2_000 });
  });
});

