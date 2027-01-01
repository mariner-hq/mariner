import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { createElement, type ReactNode } from "react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { renderHook } from "@testing-library/react";
import { renderHookWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { FakeEventSource } from "@/test/mocks/event-source";
import { useActivityEntries, useActivityFeed, useRecentActivity } from "@/hooks/use-activity";
import { eventLabel } from "@/lib/events";
import { activityKeys } from "@/lib/query-keys";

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

/** Persisted feed rows in the real `ActivityFeedEntryDto` shape. */
const FEED_ITEMS = [
  { id: "evt-1", event_name: "stream.started", event_data: { item_id: "item-1" }, created_at: 1_700_000_000 },
  { id: "evt-2", event_name: "library.scanned", event_data: { library_id: "lib-1" }, created_at: 1_700_000_100 },
  { id: "evt-3", event_name: "settings.updated", event_data: { key: "server.name" }, created_at: 1_700_000_200 },
];

beforeEach(() => {
  activityFeedMock.mockReset();
  // `useRecentActivity` subscribes to the SSE feed for live refresh; jsdom has
  // no EventSource.
  FakeEventSource.instances = [];
  vi.stubGlobal("EventSource", FakeEventSource);
});

afterEach(() => {
  vi.unstubAllGlobals();
});

describe("use-activity hooks", () => {
  it("marks every cached activity page read without touching recent events", () => {
    const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
    const unread = { entries: [{ id: "one", unread: true }], hasMore: true };
    for (const page of [1, 2]) client.setQueryData(activityKeys.feed(page), unread);
    client.setQueryData(activityKeys.recent(5), FEED_ITEMS);
    const { result } = renderHook(() => useActivityEntries(2), {
      wrapper: ({ children }: { children: ReactNode }) => createElement(QueryClientProvider, { client }, children),
    });
    result.current.markAllRead();
    for (const page of [1, 2]) {
      expect(client.getQueryData(activityKeys.feed(page))).toEqual({ entries: [{ id: "one", unread: false }], hasMore: true });
    }
    expect(client.getQueryData(activityKeys.recent(5))).toEqual(FEED_ITEMS);
  });

  it("useActivityFeed requests the real feed and maps entries to the display shape", async () => {
    activityFeedMock.mockResolvedValue(apiOk({ items: FEED_ITEMS, total: FEED_ITEMS.length }));

    const { result } = renderHookWithProvider(() => useActivityFeed());
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));

    expect(activityFeedMock).toHaveBeenCalledWith({ page: 0, per_page: 20 });
    expect(result.current.data?.entries).toEqual([
      { id: "evt-1", kind: "playback", title: eventLabel("stream.started"), time: 1_700_000_000 },
      { id: "evt-2", kind: "scan", title: eventLabel("library.scanned"), time: 1_700_000_100 },
      // Names without a natural icon category fall back to `scan`.
      { id: "evt-3", kind: "scan", title: eventLabel("settings.updated"), time: 1_700_000_200 },
    ]);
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
    // entry, so the new limit issues its own request.
    rerender({ limit: 10 });
    await vi.waitFor(() => expect(result.current.data).toEqual(items));
    expect(activityFeedMock).toHaveBeenCalledWith({ per_page: 10 });
    expect(activityFeedMock).toHaveBeenCalledTimes(2);
  });

  it("useRecentActivity invalidates the recent-activity root on a low-frequency event", () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    renderHook(() => useRecentActivity(5), {
      wrapper: ({ children }: { children: ReactNode }) =>
        createElement(QueryClientProvider, { client: queryClient }, children),
    });

    // A terminal/admin event lands on the shared stream.
    FakeEventSource.instances[0].emit("library.scanned", { library_id: "lib-1" });

    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["activity", "recent"] });
  });

  it("useRecentActivity refetches on every SSE (re)connect", () => {
    const queryClient = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    const invalidateSpy = vi.spyOn(queryClient, "invalidateQueries");

    renderHook(() => useRecentActivity(5), {
      wrapper: ({ children }: { children: ReactNode }) =>
        createElement(QueryClientProvider, { client: queryClient }, children),
    });

    invalidateSpy.mockClear();
    FakeEventSource.instances[0].reconnect();

    expect(invalidateSpy).toHaveBeenCalledWith({ queryKey: ["activity", "recent"] });
  });
});
