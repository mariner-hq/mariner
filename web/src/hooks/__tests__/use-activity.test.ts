import { beforeEach, describe, expect, it, vi } from "vitest";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { useActivityEntries, useActivityFeed, usePresence, useRecentActivity } from "@/hooks/use-activity";
import { eventLabel } from "@/lib/events";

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

/** Persisted feed rows in the real `ActivityFeedEntryDto` shape (MAR-048). */
const FEED_ITEMS = [
  { id: "evt-1", event_name: "stream.started", event_data: { item_id: "item-1" }, created_at: 1_700_000_000 },
  { id: "evt-2", event_name: "library.scanned", event_data: { library_id: "lib-1" }, created_at: 1_700_000_100 },
  { id: "evt-3", event_name: "settings.updated", event_data: { key: "server.name" }, created_at: 1_700_000_200 },
];

beforeEach(() => {
  activityFeedMock.mockReset();
});

describe("use-activity hooks", () => {
  it("useActivityFeed requests the real feed and maps entries to the display shape", async () => {
    activityFeedMock.mockResolvedValue(apiOk({ items: FEED_ITEMS, total: FEED_ITEMS.length }));

    const { result } = renderHookWithProvider(() => useActivityFeed());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(activityFeedMock).toHaveBeenCalledWith({ per_page: 50 });
    expect(result.current.data).toEqual([
      { id: "evt-1", kind: "playback", title: eventLabel("stream.started"), time: 1_700_000_000 },
      { id: "evt-2", kind: "scan", title: eventLabel("library.scanned"), time: 1_700_000_100 },
      // Names without a natural icon category fall back to `scan`.
      { id: "evt-3", kind: "scan", title: eventLabel("settings.updated"), time: 1_700_000_200 },
    ]);
  });

  it("usePresence returns who is watching now", () => {
    const { result } = renderHookWithProvider(() => usePresence());
    const presence = result.current.data ?? [];
    expect(presence.length).toBeGreaterThan(0);
    expect(presence.every((entry) => entry.name.length > 0)).toBe(true);
  });

  it("useActivityEntries exposes the real feed entries to the bell and activity page", async () => {
    activityFeedMock.mockResolvedValue(apiOk({ items: FEED_ITEMS, total: FEED_ITEMS.length }));

    const { result } = renderHookWithProvider(() => useActivityEntries());
    await vi.waitFor(() => expect(result.current.entries.length).toBeGreaterThan(0));

    expect(result.current.entries[0]).toEqual({
      id: "evt-1",
      kind: "playback",
      title: eventLabel("stream.started"),
      time: 1_700_000_000,
    });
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
