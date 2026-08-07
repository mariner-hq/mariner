import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useActivityFeed, usePresence } from "@/hooks/use-activity";

describe("use-activity hooks", () => {
  it("useActivityFeed returns feed entries", () => {
    const { result } = renderHookWithProvider(() => useActivityFeed());
    const feed = result.current.data ?? [];
    expect(feed.length).toBeGreaterThan(0);
  });

  it("usePresence returns who is watching now", () => {
    const { result } = renderHookWithProvider(() => usePresence());
    const presence = result.current.data ?? [];
    expect(presence.length).toBeGreaterThan(0);
    expect(presence.every((entry) => entry.name.length > 0)).toBe(true);
  });
});
