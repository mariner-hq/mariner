import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { useUserStats } from "@/hooks/use-user-stats";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const statsGetMock = mocks("users.stats.get");

const STATS = {
  total_watched_seconds: 36_000,
  total_completed_items: 12,
  in_progress_items: 3,
  monthly: [
    { month: "2026-07", watched_seconds: 20_000 },
    { month: "2026-06", watched_seconds: 16_000 },
  ],
  library_breakdown: [
    {
      library_id: "lib-1",
      library_name: "Movies",
      watched_seconds: 36_000,
      completed_items: 12,
    },
  ],
  top_titles: [
    {
      media_item_id: "item-1",
      title: "Example Title",
      poster_url: "https://example.test/example_title.jpg",
      watched_seconds: 20_000,
    },
  ],
};

beforeEach(() => {
  statsGetMock.mockReset();
});

describe("useUserStats", () => {
  it("returns the watch stats from the API", async () => {
    statsGetMock.mockResolvedValue(apiOk(STATS));

    const { result } = renderHookWithProvider(() => useUserStats("u-1"));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(statsGetMock).toHaveBeenCalledWith("u-1");
    expect(result.current.data).toEqual(STATS);
  });

  it("surfaces an API error instead of returning data", async () => {
    statsGetMock.mockResolvedValue({
      data: undefined,
      error: { code: "forbidden", message: "admin only" },
    });

    const { result } = renderHookWithProvider(() => useUserStats("u-1"));
    await vi.waitFor(() => expect(result.current.isError).toBe(true));

    expect(result.current.data).toBeUndefined();
  });

  it("does not fetch while the id is empty", () => {
    const { result } = renderHookWithProvider(() => useUserStats(""));

    expect(result.current.isPending).toBe(true);
    expect(statsGetMock).not.toHaveBeenCalled();
  });
});
