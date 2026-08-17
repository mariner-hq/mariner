import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { ActivityPage } from "@/pages/activity/ActivityPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { eventLabel } from "@/lib/events";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);

const feedMock = mocks("events.activity_feed.get");

/** Real `ActivityFeedEntryDto` rows — `created_at` 0 renders "Just now". */
const FEED_ITEMS = [
  { id: "evt-1", event_name: "stream.started", event_data: { item_id: "item-1" }, created_at: 0 },
  { id: "evt-2", event_name: "library.scanned", event_data: { library_id: "lib-1" }, created_at: 0 },
];

beforeEach(() => {
  feedMock.mockReset();
});

describe("ActivityPage", () => {
  it("renders the real feed entries with relative times", async () => {
    feedMock.mockResolvedValue(apiOk({ items: FEED_ITEMS, total: FEED_ITEMS.length }));
    renderWithProvider(<ActivityPage />);

    expect(await screen.findByText(eventLabel("stream.started"))).toBeInTheDocument();
    expect(screen.getByText(eventLabel("library.scanned"))).toBeInTheDocument();
    expect(screen.getAllByText(strings.activity.now).length).toBeGreaterThan(0);
  });

  it("keeps entries rendered after mark-all-read (read state is client-cache only)", async () => {
    feedMock.mockResolvedValue(apiOk({ items: FEED_ITEMS, total: FEED_ITEMS.length }));
    renderWithProvider(<ActivityPage />);

    const markAllRead = await screen.findByRole("button", { name: strings.activity.markAllRead });
    fireEvent.click(markAllRead);

    // The server has no read tracking — entries arrive unread-free and stay
    // visible; markAllRead is the cache-level contract the planned
    // per-profile read state (MAR-058) will slot into.
    expect(screen.getByText(eventLabel("stream.started"))).toBeInTheDocument();
  });
});
