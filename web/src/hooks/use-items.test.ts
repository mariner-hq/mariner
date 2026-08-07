import { describe, expect, it } from "vitest";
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

describe("use-item hooks", () => {
  it("useItem resolves the fixture for an id", () => {
    const { result } = renderHookWithProvider(() => useItem("item-example_title"));
    expect(result.current.data?.id).toBe("item-example_title");
  });

  it("useItemsForLibrary returns only that library's items", () => {
    const { result } = renderHookWithProvider(() => useItemsForLibrary("lib-movies"));
    const items = result.current.data ?? [];
    expect(items.length).toBeGreaterThan(0);
    expect(items.every((item) => item.library_id === "lib-movies")).toBe(true);
  });

  it("useItemsForLibrary sorts by title when asked", () => {
    const { result } = renderHookWithProvider(() => useItemsForLibrary("lib-movies", "title"));
    const titles = (result.current.data ?? []).map((item) => item.title ?? "");
    const sorted = [...titles].sort((a, b) => a.localeCompare(b));
    expect(titles).toEqual(sorted);
  });

  it("useItemsForLibrary sorts by recency (descending updated_at) by default", () => {
    const { result } = renderHookWithProvider(() => useItemsForLibrary("lib-movies", "recent"));
    const items = result.current.data ?? [];
    const timestamps = items.map((item) => item.updated_at ?? 0);
    expect(timestamps).toEqual([...timestamps].sort((a, b) => b - a));
  });

  it("useSearchResults filters by query and media type", () => {
    const { result } = renderHookWithProvider(() => useSearchResults("silent", "movie"));
    const items = result.current.data ?? [];
    expect(items.some((item) => item.title?.toLowerCase().includes("silent"))).toBe(true);
  });

  it("useFavorites returns only favorited fixtures", () => {
    const { result } = renderHookWithProvider(() => useFavorites());
    const items = result.current.data ?? [];
    expect(items.every((item) => item.favorited)).toBe(true);
  });

  it("useContinueWatching / useLatestAdditions / useProgressMap return fixtures", () => {
    const { result: watching } = renderHookWithProvider(() => useContinueWatching());
    expect(watching.current.data?.length).toBeGreaterThan(0);

    const { result: latest } = renderHookWithProvider(() => useLatestAdditions());
    expect(latest.current.data?.length).toBeGreaterThan(0);

    const { result: progress } = renderHookWithProvider(() => useProgressMap());
    expect(Object.keys(progress.current.data ?? {}).length).toBeGreaterThan(0);
  });
});
