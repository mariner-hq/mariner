import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { makeItem } from "@/test/factories";
import { renderHookWithProvider } from "@/test/render-page";
import { useDuplicates, useRemoveDuplicateItem } from "@/hooks/use-duplicates";
import { useLibraries } from "@/hooks/use-libraries";
import { useItem } from "@/hooks/use-items";
import { apiOk } from "@/test/api";
import type { components } from "@/types/api";

type DuplicateGroupResponse = components["schemas"]["DuplicateGroupResponse"];

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const duplicatesMock = mocks("admin.duplicates.get");
const librariesMock = mocks("libraries.list.get");
const itemMock = mocks("items.getById.get");
const deleteItemMock = mocks("items.deleteById.delete");

const GROUP: DuplicateGroupResponse = {
  size: 4_294_967_296,
  duration_seconds: 5400,
  item_count: 2,
  items: [
    { id: "item-1", title: "Movie", path: "/media/movies/movie.mkv", library_name: "Movies", size: 2_147_483_648 },
    { id: "item-2", title: "Movie", path: "/media/movies/movie-copy.mkv", library_name: "Movies", size: 2_147_483_648 },
  ],
};

beforeEach(() => {
  duplicatesMock.mockReset();
  librariesMock.mockReset();
  itemMock.mockReset();
  deleteItemMock.mockReset();
});

describe("use-duplicates hooks", () => {
  it("useDuplicates returns the duplicate groups from the API", async () => {
    duplicatesMock.mockResolvedValue(apiOk([GROUP]));

    const { result } = renderHookWithProvider(() => useDuplicates());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(result.current.data).toEqual([GROUP]);
  });

  it("useDuplicates surfaces an API error with no data", async () => {
    duplicatesMock.mockRejectedValue({ code: "forbidden", message: "Admin only" });

    const { result } = renderHookWithProvider(() => useDuplicates());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("useRemoveDuplicateItem surfaces a failed delete without refetching duplicates", async () => {
    duplicatesMock.mockResolvedValue(apiOk([GROUP]));
    deleteItemMock.mockResolvedValue({
      data: undefined,
      error: { code: "not_found", message: "item not found" },
      response: new Response(),
    });

    const { result } = renderHookWithProvider(() => ({
      duplicates: useDuplicates(),
      remove: useRemoveDuplicateItem(),
    }));
    await vi.waitFor(() => expect(result.current.duplicates.isSuccess).toBe(true));
    const duplicatesCalls = duplicatesMock.mock.calls.length;

    await expect(result.current.remove.mutateAsync("item-1")).rejects.toMatchObject({ code: "not_found" });

    expect(deleteItemMock).toHaveBeenCalledWith("item-1");
    expect(duplicatesMock.mock.calls.length).toBe(duplicatesCalls);
  });

  it("useRemoveDuplicateItem deletes the item and refetches duplicates, libraries, and the item detail", async () => {
    duplicatesMock.mockResolvedValue(apiOk([GROUP]));
    librariesMock.mockResolvedValue(apiOk([]));
    itemMock.mockResolvedValue(apiOk(makeItem({ id: "item-1" })));
    deleteItemMock.mockResolvedValue(apiOk(undefined));

    const { result } = renderHookWithProvider(() => ({
      duplicates: useDuplicates(),
      libraries: useLibraries(),
      detail: useItem("item-1"),
      remove: useRemoveDuplicateItem(),
    }));
    await vi.waitFor(() => expect(result.current.duplicates.isSuccess).toBe(true));
    await vi.waitFor(() => expect(result.current.libraries.isSuccess).toBe(true));
    await vi.waitFor(() => expect(result.current.detail.isSuccess).toBe(true));

    const duplicatesCalls = duplicatesMock.mock.calls.length;
    const librariesCalls = librariesMock.mock.calls.length;
    const itemCalls = itemMock.mock.calls.length;

    await result.current.remove.mutateAsync("item-1");

    expect(deleteItemMock).toHaveBeenCalledWith("item-1");
    await vi.waitFor(() => expect(duplicatesMock.mock.calls.length).toBeGreaterThan(duplicatesCalls));
    await vi.waitFor(() => expect(librariesMock.mock.calls.length).toBeGreaterThan(librariesCalls));
    await vi.waitFor(() => expect(itemMock.mock.calls.length).toBeGreaterThan(itemCalls));
  });
});
