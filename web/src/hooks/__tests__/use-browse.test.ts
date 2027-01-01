import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { makeItem, makeMovieEntry } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { entryId } from "@/lib/library-item";
import { useBrowseEntries, useBrowseFavorites } from "@/hooks/use-browse";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const listMock = mocks("browse.list.post");
const favoritesMock = mocks("browse.favorites.post");

const PAGE = { limit: 24, offset: 0, total: 0, items: [] as ReturnType<typeof makeMovieEntry>[] };

beforeEach(() => {
  listMock.mockReset();
  favoritesMock.mockReset();
});

describe("useBrowseEntries", () => {
  it("posts the scope, sort tokens, and filter group", async () => {
    listMock.mockResolvedValue(apiOk({ ...PAGE, items: [makeMovieEntry({ id: "a" })], total: 1 }));

    const { result } = renderHookWithProvider(() =>
      useBrowseEntries({ kind: "library", id: "lib-1" }, "rating_desc,title_asc", {}),
    );
    await waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(listMock).toHaveBeenCalledWith({
      scope: { kind: "library", id: "lib-1" },
      filter: undefined,
      sorts: ["rating_desc", "title_asc"],
      offset: 0,
      limit: 24,
    }, { signal: expect.any(AbortSignal) });
    expect(entryId(result.current.items[0])).toBe("a");
    expect(result.current.total).toBe(1);
    expect(result.current.hasMore).toBe(false);
  });

  it("sends the compiled filter node when filters are active", async () => {
    listMock.mockResolvedValue(apiOk(PAGE));

    renderHookWithProvider(() =>
      useBrowseEntries({ kind: "genre", id: "g1" }, "title_asc", { year_gte: "2000" }),
    );
    await waitFor(() => expect(listMock).toHaveBeenCalled());

    const body = listMock.mock.calls[0][0] as { filter: unknown };
    expect(body.filter).toEqual({
      kind: "group",
      conjunction: "and",
      children: [
        {
          kind: "clause",
          field: "year",
          operator: "gte",
          value: { type: "number", value: 2000 },
        },
        {
          kind: "clause",
          field: "kind",
          operator: "not_in",
          value: { type: "text_list", value: ["music"] },
        },
      ],
    });
  });

  it("stays idle until the scope id resolves", () => {
    const { result } = renderHookWithProvider(() =>
      useBrowseEntries({ kind: "library", id: "" }, "title_asc", {}),
    );
    expect(result.current.fetchStatus).toBe("idle");
    expect(listMock).not.toHaveBeenCalled();
  });

  it("resets the accumulator when the sort changes", async () => {
    listMock.mockResolvedValueOnce(apiOk({ ...PAGE, items: [makeMovieEntry({ id: "one" })], total: 1 }));

    const { result, rerender } = renderHookWithProvider(
      ({ sort }: { sort: string }) => useBrowseEntries({ kind: "library", id: "lib-1" }, sort, {}),
      { sort: "added_desc" },
    );
    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(entryId(result.current.items[0])).toBe("one");

    listMock.mockResolvedValueOnce(apiOk({ ...PAGE, items: [makeMovieEntry({ id: "two" })], total: 1 }));
    rerender({ sort: "title_asc" });

    await waitFor(() => expect(entryId(result.current.items[0])).toBe("two"));
  });

  it("loadMore appends the next page", async () => {
    const page1 = Array.from({ length: 24 }, (_, i) => makeMovieEntry({ id: `p1-${i}` }));
    const page2 = [makeMovieEntry({ id: "p2-0" })];
    listMock
      .mockResolvedValueOnce(apiOk({ ...PAGE, items: page1, total: 25 }))
      .mockResolvedValueOnce(apiOk({ limit: 24, offset: 24, total: 25, items: page2 }));

    const { result } = renderHookWithProvider(() =>
      useBrowseEntries({ kind: "library", id: "lib-1" }, "title_asc", {}),
    );
    await waitFor(() => expect(result.current.items).toHaveLength(24));
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await waitFor(() => expect(result.current.items).toHaveLength(25));
    expect(entryId(result.current.items[24])).toBe("p2-0");
    expect(result.current.hasMore).toBe(false);
  });
});

describe("useBrowseFavorites", () => {
  it("uses the supplied cursor and drops a shortened favorites tail", async () => {
    const first = { ...PAGE, items: [makeItem({ id: "a" }), makeItem({ id: "b" })], total: 4, next_cursor: "after-b" };
    const last = { ...PAGE, items: [makeItem({ id: "c" }), makeItem({ id: "d" })], total: 4 };
    favoritesMock.mockResolvedValueOnce(apiOk(first)).mockResolvedValueOnce(apiOk(last))
      .mockResolvedValueOnce(apiOk({ ...first, total: 3 }))
      .mockResolvedValueOnce(apiOk({ ...last, total: 3, items: last.items.slice(0, 1) }));
    const { result } = renderHookWithProvider(() => useBrowseFavorites("added_desc", {}));
    await waitFor(() => expect(result.current.hasMore).toBe(true));
    act(() => result.current.loadMore());
    await waitFor(() => expect(result.current.items).toHaveLength(4));
    expect(favoritesMock.mock.calls[1][0]).toMatchObject({ cursor: "after-b" });
    expect(favoritesMock.mock.calls[1][0]).not.toHaveProperty("offset");
    await act(async () => { await result.current.refetch(); });
    await waitFor(() => expect(result.current.items.map((row) => row.id)).toEqual(["a", "b", "c"]));
    expect(result.current.hasMore).toBe(false);
  });

  it("posts to the flat favorites endpoint", async () => {
    favoritesMock.mockResolvedValue(
      apiOk({ limit: 24, offset: 0, total: 1, items: [makeItem({ id: "fav" })] }),
    );

    const { result } = renderHookWithProvider(() => useBrowseFavorites("added_desc", {}));
    await waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(favoritesMock).toHaveBeenCalledWith({
      scope: { kind: "favorites" },
      filter: expect.objectContaining({
        children: [expect.objectContaining({ field: "kind", operator: "not_in", value: { type: "text_list", value: ["music"] } })],
      }),
      sorts: ["added_desc"],
      offset: 0,
      limit: 24,
    }, { signal: expect.any(AbortSignal) });
    expect(result.current.items[0].id).toBe("fav");
  });
});
