import { waitFor } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { useRoadmapReleases } from "@/hooks/use-meta";

describe("useRoadmapReleases", () => {
  it("returns the roadmap releases as an async query", async () => {
    const { result } = renderHookWithProvider(() => useRoadmapReleases());

    await waitFor(() => expect(result.current.isSuccess).toBe(true));
    const releases = result.current.data ?? [];
    expect(releases.length).toBeGreaterThan(0);
    expect(releases.every((release) => release.version.length > 0)).toBe(true);
    expect(releases.every((release) => release.releasedAt > 0)).toBe(true);
    expect(releases.every((release) => release.changes.length > 0)).toBe(true);
  });
});
