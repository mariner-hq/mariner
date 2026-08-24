import { beforeEach, describe, expect, it, vi } from "vitest";
import { act } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeMovieEntry } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { useGenre, useGenreItems } from "@/hooks/use-genres";
import { apiOk } from "@/test/api";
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

const genreGetMock = mocks("genres.getById.get");
const genreItemsMock = mocks("genres.items.get");

const GENRE = { id: "g-1", name: "action", item_count: 2, created_at: 1, updated_at: 1 };
const PAGE_SIZE = 24;

beforeEach(() => {
  genreGetMock.mockReset();
  genreItemsMock.mockReset();
});

describe("useGenre", () => {
  it("fetches a genre by id", async () => {
    genreGetMock.mockResolvedValue(apiOk(GENRE));

    const { result } = renderHookWithProvider(() => useGenre("g-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.data).toEqual(GENRE);
    expect(genreGetMock).toHaveBeenCalledWith("g-1");
  });
});

describe("useGenreItems", () => {
  it("fetches the first page of genre items", async () => {
    const items = [makeMovieEntry({ id: "item-1" }), makeMovieEntry({ id: "item-2" })];
    genreItemsMock.mockResolvedValue(apiOk({ items, total: 2, offset: 0, limit: PAGE_SIZE }));

    const { result } = renderHookWithProvider(() => useGenreItems("g-1"));

    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items).toHaveLength(2);
    expect(result.current.hasMore).toBe(false);
    expect(genreItemsMock).toHaveBeenCalledWith("g-1", { limit: PAGE_SIZE, offset: 0 });
  });

  it("loadMore appends the next page", async () => {
    const page1 = Array.from({ length: PAGE_SIZE }, (_, i) => makeMovieEntry({ id: `p1-${i}` }));
    const page2 = [makeMovieEntry({ id: "p2-0" }), makeMovieEntry({ id: "p2-1" })];

    genreItemsMock
      .mockResolvedValueOnce(apiOk({ items: page1, total: PAGE_SIZE + 2, offset: 0, limit: PAGE_SIZE }))
      .mockResolvedValueOnce(apiOk({ items: page2, total: PAGE_SIZE + 2, offset: PAGE_SIZE, limit: PAGE_SIZE }));

    const { result } = renderHookWithProvider(() => useGenreItems("g-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.items).toHaveLength(PAGE_SIZE);
    expect(result.current.hasMore).toBe(true);

    act(() => result.current.loadMore());

    await vi.waitFor(() => expect(result.current.items).toHaveLength(PAGE_SIZE + 2));
    expect(entryId(result.current.items[PAGE_SIZE])).toBe("p2-0");
    expect(result.current.hasMore).toBe(false);
  });

  it("resets items when the genre id changes", async () => {
    genreItemsMock
      .mockResolvedValueOnce(apiOk({ items: [makeMovieEntry({ id: "g1-item" })], total: 1, offset: 0, limit: PAGE_SIZE }))
      .mockResolvedValueOnce(apiOk({ items: [makeMovieEntry({ id: "g2-item" })], total: 1, offset: 0, limit: PAGE_SIZE }));

    const { result, rerender } = renderHookWithProvider(({ id }: { id: string }) => useGenreItems(id), { id: "g-1" });
    await vi.waitFor(() => expect(entryId(result.current.items[0])).toBe("g1-item"));

    rerender({ id: "g-2" });

    await vi.waitFor(() => expect(entryId(result.current.items[0])).toBe("g2-item"));
    expect(result.current.items).toHaveLength(1);
  });
});
