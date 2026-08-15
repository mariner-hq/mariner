import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { useActivityFeed, usePresence, useRecentActivity } from "@/hooks/use-activity";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const activityFeedMock = mocks("events.activity_feed.get");

beforeEach(() => {
  activityFeedMock.mockReset();
});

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

  it("useRecentActivity requests the newest feed entries and returns their items", async () => {
    const items = [
      { id: "evt-1", event_name: "library.scanned", event_data: { library_id: "lib-1" }, created_at: 1_700_000_000 },
      { id: "evt-2", event_name: "stream.started", event_data: { item_id: "item-1" }, created_at: 1_700_000_100 },
    ];
    activityFeedMock.mockResolvedValue(apiOk({ items, total: 2 }));

    const { result, rerender } = renderHookWithProvider(({ limit }: { limit: number }) => useRecentActivity(limit), {
      limit: 5,
    });
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(activityFeedMock).toHaveBeenCalledWith({ per_page: 5 });
    expect(result.current.data).toEqual(items);

    // The query key includes the limit — changing 5→10 is a separate cache
    // entry, so the new limit issues its own request instead of reusing the
    // 5-item payload.
    rerender({ limit: 10 });
    await vi.waitFor(() => expect(result.current.data).toEqual(items));
    expect(activityFeedMock).toHaveBeenCalledWith({ per_page: 10 });
    expect(activityFeedMock).toHaveBeenCalledTimes(2);
  });
});
