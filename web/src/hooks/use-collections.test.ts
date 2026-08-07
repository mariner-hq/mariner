import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useCollection, useCollectionItems, useCollections } from "@/hooks/use-collections";

describe("use-collection hooks", () => {
  it("useCollections returns the fixture collections", () => {
    const { result } = renderHookWithProvider(() => useCollections());
    const collections = result.current.data ?? [];
    expect(collections.length).toBeGreaterThan(0);
  });

  it("useCollection resolves one collection by id", () => {
    const { result } = renderHookWithProvider(() => useCollection("col-scifi"));
    expect(result.current.data?.id).toBe("col-scifi");
  });

  it("useCollectionItems returns the collection's items", () => {
    const { result } = renderHookWithProvider(() => useCollectionItems("col-scifi"));
    const items = result.current.data ?? [];
    expect(items.length).toBeGreaterThan(0);
  });
});
