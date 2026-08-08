import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useRoadmapReleases } from "@/hooks/use-meta";

describe("useRoadmapReleases", () => {
  it("returns the roadmap releases", () => {
    const { result } = renderHookWithProvider(() => useRoadmapReleases());
    const releases = result.current.data ?? [];
    expect(releases.length).toBeGreaterThan(0);
    expect(releases.every((release) => release.version.length > 0)).toBe(true);
  });
});
