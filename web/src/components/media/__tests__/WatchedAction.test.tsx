import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { WatchedAction } from "@/components/media/WatchedAction";
import { ToastContext } from "@/components/ui/use-toast";
import { snapshot } from "@/features/player/__tests__/playback-snapshot";
import { strings } from "@/lib/strings";

const clientRef = vi.hoisted((): { current: ReturnType<typeof createClientMockShape> | null } => ({ current: null }));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});
const mocks = createClientMocksFromRef(clientRef);
const read = mocks("playback.items.playback_sync.get");
const put = mocks("playback.items.playback_sync.put");
const watched = snapshot({
  media_item_id: "one", position_seconds: 0, duration_seconds: 0, completed: true, updated_at: 1,
});

beforeEach(() => {
  read.mockReset().mockResolvedValue(apiOk(snapshot()));
  put.mockReset();
});

describe("WatchedAction", () => {
  it("uses the acknowledged revision when clearing an unknown-duration completion", async () => {
    put.mockResolvedValueOnce(apiOk({ ...watched, outcome: "applied" }))
      .mockResolvedValueOnce(apiOk({ ...snapshot(null, 2), outcome: "applied" }));
    renderWithProvider(<WatchedAction itemId="one" />);
    fireEvent.click(await screen.findByRole("button", { name: "Mark as watched" }));
    fireEvent.click(await screen.findByRole("button", { name: "Mark as unwatched" }));
    expect(await screen.findByRole("button", { name: "Mark as watched" })).toBeEnabled();
    expect(put).toHaveBeenNthCalledWith(1, "one", {
      expected_viewer: "viewer", mutation_id: expect.any(String), base_revision: 0, intent: "watched",
    });
    expect(put).toHaveBeenNthCalledWith(2, "one", {
      expected_viewer: "viewer", mutation_id: expect.any(String), base_revision: 1, intent: "reset",
    });
    expect(read).toHaveBeenCalledOnce();
  });

  it("reports a menu conflict without retrying against another revision", async () => {
    const show = vi.fn();
    put.mockResolvedValue(apiOk({ ...snapshot(null, 1), outcome: "conflict" }));
    renderWithProvider(<ToastContext.Provider value={{ show }}>
      <WatchedAction itemId="one" menu />
    </ToastContext.Provider>);
    fireEvent.click(await screen.findByRole("menuitem", { name: "Mark as watched" }));
    await waitFor(() => expect(show).toHaveBeenCalledWith(strings.itemActions.watchedFailed));
    expect(put).toHaveBeenCalledOnce();
    expect(screen.queryByText("Mark as unwatched")).not.toBeInTheDocument();
  });

  it("keeps a late acknowledgement bound to the original episode", async () => {
    let release = () => {};
    const pending = new Promise<void>(resolve => { release = resolve; });
    put.mockImplementationOnce(async () => {
      await pending;
      return apiOk({ ...watched, outcome: "applied" });
    });
    const cache = new QueryClient();
    const page = render(<WatchedAction itemId="one" />, {
      wrapper: ({ children }) => <QueryClientProvider client={cache}>{children}</QueryClientProvider>,
    });
    fireEvent.click(await screen.findByRole("button", { name: "Mark as watched" }));
    await waitFor(() => expect(put).toHaveBeenCalledOnce());
    page.rerender(<WatchedAction itemId="two" />);
    expect(await screen.findByRole("button", { name: "Mark as watched" })).toBeEnabled();
    await act(async () => { release(); });
    expect(screen.getByRole("button", { name: "Mark as watched" })).toBeEnabled();
  });
});
