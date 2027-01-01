import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { beforeEach, describe, expect, it, vi } from "vitest";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { authKeys, itemKeys } from "@/lib/query-keys";
import { DropdownMenu, DropdownMenuItem } from "@/components/ui/DropdownMenu";
import type { ReactElement } from "react";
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

function renderWithProvider(ui: ReactElement) {
  const cache = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  cache.setQueryData(authKeys.me, { id: "viewer" });
  render(<QueryClientProvider client={cache}>{ui}</QueryClientProvider>);
  return cache;
}

function menu() {
  return <DropdownMenu trigger="open" label="actions">
    <DropdownMenuItem>Before</DropdownMenuItem>
    <WatchedAction itemId="one" menu />
    <DropdownMenuItem>After</DropdownMenuItem>
  </DropdownMenu>;
}

describe("WatchedAction", () => {
  it("does not fetch watched state for a grid of closed menus", () => {
    renderWithProvider(<>{Array.from({ length: 20 }, (_, index) =>
      <DropdownMenu key={index} label={`actions ${index}`} trigger="open">
        <WatchedAction itemId={String(index)} menu />
      </DropdownMenu>)}</>);
    expect(screen.getAllByRole("button")).toHaveLength(20);
    expect(read).not.toHaveBeenCalled();
  });

  it("does not reuse embedded playback on an account change", async () => {
    const cache = renderWithProvider(<WatchedAction itemId="one" detail={watched} />);
    expect(await screen.findByText("Mark as unwatched")).toBeEnabled();
    act(() => { cache.setQueryData(authKeys.me, { id: "other" }); });
    expect(await screen.findByText(strings.error.retry)).toBeEnabled();
    expect(screen.queryByText("Mark as unwatched")).toBeNull();
    expect(read).not.toHaveBeenCalled();
  });

  it("preserves a newer revision when navigating back to a cached detail", async () => {
    const cache = new QueryClient();
    cache.setQueryData(authKeys.me, { id: "viewer" });
    const page = render(<WatchedAction itemId="one" detail={watched} />, {
      wrapper: ({ children }) => <QueryClientProvider client={cache}>{children}</QueryClientProvider>,
    });
    put.mockResolvedValue(apiOk({ ...snapshot(null, 2), outcome: "applied" }));
    fireEvent.click(await screen.findByText("Mark as unwatched"));
    await screen.findByText("Mark as watched");
    page.rerender(<WatchedAction itemId="two" detail={snapshot()} />);
    page.rerender(<WatchedAction itemId="one" detail={watched} />);
    expect(screen.getByText("Mark as watched")).toBeEnabled();
    expect(read).not.toHaveBeenCalled();
  });

  it("only retries the read until the outcome is known", async () => {
    read.mockResolvedValueOnce(apiOk(snapshot())).mockRejectedValueOnce(new Error("offline")).mockResolvedValue(apiOk(watched));
    put.mockRejectedValue(new Error("lost"));
    renderWithProvider(<WatchedAction itemId="one" />);
    fireEvent.click(await screen.findByText("Mark as watched"));
    fireEvent.click(await screen.findByText(strings.error.retry));
    expect(await screen.findByText("Mark as unwatched")).toBeEnabled();
    expect(put).toHaveBeenCalledOnce();
    expect(read).toHaveBeenCalledTimes(3);
  });

  it("discards a late response after the auth boundary replaces the query", async () => {
    const show = vi.fn();
    const cache = renderWithProvider(<ToastContext.Provider value={{ show }}><WatchedAction itemId="one" /></ToastContext.Provider>);
    const key = itemKeys.playback("one", "viewer");
    put.mockImplementationOnce(() => {
      cache.removeQueries({ queryKey: key });
      cache.setQueryData(key, snapshot());
      return apiOk({ ...watched, outcome: "applied" });
    });
    fireEvent.click(await screen.findByText("Mark as watched"));
    await waitFor(() => expect(put).toHaveBeenCalledOnce());
    expect(show).not.toHaveBeenCalled();
    expect(cache.getQueryData(key)).toEqual(snapshot());
  });

  it("rejects a read for another tab's changed cookie", async () => {
    read.mockResolvedValue(apiOk({ ...watched, viewer_id: "other" }));
    renderWithProvider(<WatchedAction itemId="one" />);
    expect(await screen.findByText(strings.error.retry)).toBeEnabled();
    expect(put).not.toHaveBeenCalled();
  });

  it("skips loading actions on ArrowDown", () => {
    read.mockReturnValue(new Promise(() => {}));
    renderWithProvider(menu());
    fireEvent.click(screen.getByText("open"));
    fireEvent.keyDown(screen.getByText("Before"), { key: "ArrowDown" });
    expect(screen.getByText("After")).toHaveFocus();
  });

  it("keeps the dropdown open while retrying the read", async () => {
    read.mockRejectedValueOnce(new Error("offline"));
    renderWithProvider(menu());
    fireEvent.click(screen.getByText("open"));
    fireEvent.click(await screen.findByText(strings.error.retry));
    expect(await screen.findByText("Mark as watched")).toBeEnabled();
  });

  it("shares pending state across menu reopen and detail", async () => {
    put.mockReturnValue(new Promise(() => {}));
    renderWithProvider(<>{menu()}<WatchedAction itemId="one" /></>);
    await screen.findByText("Mark as watched");
    fireEvent.click(screen.getByText("open"));
    fireEvent.click(await screen.findByRole("menuitem", { name: "Mark as watched" }));
    fireEvent.click(screen.getByText("open"));
    await waitFor(() => expect(screen.getByRole("button", { name: "Mark as watched" })).toBeDisabled());
    expect(screen.getByRole("menuitem", { name: "Mark as watched" })).toBeDisabled();
    expect(put).toHaveBeenCalledOnce();
  });

  it("reconciles an ambiguous save without repeating it", async () => {
    read.mockResolvedValueOnce(apiOk(snapshot())).mockResolvedValue(apiOk(watched));
    put.mockRejectedValue(new Error("lost"));
    const show = vi.fn();
    renderWithProvider(<ToastContext.Provider value={{ show }}><WatchedAction itemId="one" /></ToastContext.Provider>);
    fireEvent.click(await screen.findByText("Mark as watched"));
    expect(await screen.findByText("Mark as unwatched")).toBeEnabled();
    expect(put).toHaveBeenCalledOnce();
    expect(show).toHaveBeenCalledWith(strings.itemActions.watched);
  });

  it("keeps the command identity for explicit retry after an unconfirmed save", async () => {
    put.mockRejectedValueOnce(new Error("lost")).mockResolvedValue(apiOk({ ...watched, outcome: "duplicate" }));
    renderWithProvider(<WatchedAction itemId="one" />);
    fireEvent.click(await screen.findByText("Mark as watched"));
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    fireEvent.click(await screen.findByText(strings.error.retry));
    await screen.findByText("Mark as unwatched");
    expect(put.mock.calls[1]).toEqual(put.mock.calls[0]);
  });

  it("does not toast a stale success over a newer reset", async () => {
    const show = vi.fn();
    const cache = renderWithProvider(<ToastContext.Provider value={{ show }}><WatchedAction itemId="one" /></ToastContext.Provider>);
    put.mockImplementationOnce(() => {
      cache.setQueryData(itemKeys.playback("one", "viewer"), snapshot(null, 2));
      return apiOk({ ...watched, outcome: "applied" });
    });
    fireEvent.click(await screen.findByText("Mark as watched"));
    await waitFor(() => expect(put).toHaveBeenCalledOnce());
    expect(show).not.toHaveBeenCalledWith(strings.itemActions.watched);
  });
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
    cache.setQueryData(authKeys.me, { id: "viewer" });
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
