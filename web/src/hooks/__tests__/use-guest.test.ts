import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useGuestLibraryItems, useGuestRequestItem } from "@/hooks/use-guest";

describe("use-guest hooks", () => {
  it("useGuestLibraryItems returns a token-scoped slice", () => {
    const { result } = renderHookWithProvider(() => useGuestLibraryItems());
    const items = result.current.data ?? [];
    expect(items.length).toBeGreaterThan(0);
    // The guest library is deliberately a small subset of the fixtures.
    expect(items.length).toBeLessThanOrEqual(8);
  });

  it("useGuestRequestItem returns the preview card fixture", () => {
    const { result } = renderHookWithProvider(() => useGuestRequestItem());
    expect(result.current.data?.title).toBeDefined();
  });
});
