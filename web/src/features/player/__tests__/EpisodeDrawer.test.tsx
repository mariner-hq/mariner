import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { createClientMocksFromRef, createClientMockShape } from "@/test/mocks/client";
import { EpisodeDrawer } from "@/features/player/components/EpisodeDrawer";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";
import { authKeys } from "@/lib/query-keys";
import { snapshot } from "./playback-snapshot";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  clientRef.current = createClientMockShape();
  return { client: clientRef.current };
});
const mock = createClientMocksFromRef(clientRef);
const seasons = mock("shows.seasons.get");
const items = mock("shows.seasons.items.get");
const progress = mock("playback.playback_sync.snapshots.post");

const season = { id: "s1", show_id: "show", season_number: 1, created_at: 0, updated_at: 0, needs_review: false };
const other = { ...season, id: "s2", season_number: 2 };

it("abandons a late playing-row lookup on a season change", async () => {
  let pending: AbortSignal | undefined;
  items.mockResolvedValueOnce(apiOk({ offset: 0, total: 2, items: [{ id: "one", episode_number: 1 }] }))
    .mockImplementationOnce((_id, _params, { signal }) => {
      pending = signal;
      return new Promise(() => {});
    })
    .mockResolvedValueOnce(apiOk({ offset: 0, total: 0, items: [] }));
  progress.mockResolvedValue(apiOk({ items: [] }));
  open();
  await waitFor(() => expect(pending?.aborted).toBe(false));
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "s2" } });
  await screen.findByText(strings.player.noEpisodes);
  expect(pending?.aborted).toBe(true);
});

it("observes another season, recovers a timeout and deduplicates overlapping pages without moving focus", async () => {
  let reveal = () => {};
  vi.stubGlobal("IntersectionObserver", class {
    constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
    observe(node: HTMLElement) {
      if (node.querySelector('[role="status"]')) reveal = () => this.callback([{ isIntersecting: true }]);
    }
    disconnect() {}
  });
  const rows = Array.from({ length: 50 }, (_, i) => ({ id: `${i}`, title: `Row ${i}`, episode_number: i }));
  items.mockResolvedValueOnce(apiOk({ offset: 0, total: 0, items: [] }))
    .mockResolvedValueOnce(apiOk({ offset: 0, total: 52, items: rows }))
    .mockRejectedValueOnce(new DOMException("timeout", "TimeoutError"))
    .mockResolvedValueOnce(apiOk({ offset: 50, total: 52, items: [rows[49], { id: "tail", title: "Tail", episode_number: 51 }] }));
  open();
  await screen.findByText(strings.player.noEpisodes);
  const select = screen.getByRole("combobox");
  select.focus();
  fireEvent.change(select, { target: { value: "s2" } });
  await screen.findByText("Row 49");
  act(reveal);
  await screen.findByText(strings.pagination.pageInterrupted);
  expect(select).toHaveFocus();
  fireEvent.click(screen.getByText(strings.pagination.loadMore));
  await screen.findByText("Tail");
  expect(screen.getAllByText("Row 49")).toHaveLength(1);
  expect(items).toHaveBeenCalledTimes(4);
});

function open() {
  const onSelect = vi.fn();
  const onClose = vi.fn();
  seasons.mockResolvedValue(apiOk([season, other]));
  const utils = renderWithProvider(
    <EpisodeDrawer currentId="playing" currentSeason={season} showId="show" onSelect={onSelect} onClose={onClose} />,
  );
  act(() => { utils.queryClient.setQueryData(authKeys.me, { id: "viewer" }); });
  return { onSelect, onClose, ...utils };
}

const completed = (id: string) => snapshot({ media_item_id: id, completed: true, position_seconds: 0, duration_seconds: 0, updated_at: 1 });

it("keeps unavailable episodes distinct from malformed progress", async () => {
  items.mockResolvedValue(apiOk({ offset: 0, total: 2, items: [
    { id: "one", episode_number: 1, title: "Unknown" }, { id: "two", episode_number: 2, title: "Known" },
  ] }));
  progress.mockResolvedValue(apiOk({ version: 1, items: [
    { media_item_id: "one", snapshot: null }, { media_item_id: "two", snapshot: completed("two") },
  ] }));
  open();
  await screen.findByText(strings.player.episodeWatched);
  expect(screen.getByRole("button", { name: /Unknown/ })).not.toHaveTextContent(strings.player.episodeWatched);
  expect(screen.queryByText(strings.player.progressUnavailable, { exact: false })).toBeNull();
});

it.each([
  { ...completed("one"), viewer_id: "other" }, completed("wrong"),
  { ...completed("one"), version: 2 }, { ...completed("one"), revision: -1 },
  { ...completed("one"), state: { ...completed("one").state, position_seconds: -1 } },
])("rejects invalid episode progress %#", async invalid => {
  items.mockResolvedValue(apiOk({ offset: 0, total: 1, items: [{ id: "one", episode_number: 1 }] }));
  progress.mockResolvedValue(apiOk({ version: 1, items: [{ media_item_id: "one", snapshot: invalid }] }));
  open();
  await screen.findByText(strings.player.progressUnavailable, { exact: false });
  expect(screen.queryByText(strings.player.episodeWatched)).toBeNull();
});

afterEach(() => {
  vi.resetAllMocks();
  vi.unstubAllGlobals();
  Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
});

it("defers offscreen progress requests until the catalog page enters view", async () => {
  const reveal: Array<() => void> = [];
  vi.stubGlobal("IntersectionObserver", class {
    constructor(private callback: (entries: { isIntersecting: boolean }[]) => void) {}
    observe() { reveal.push(() => this.callback([{ isIntersecting: true }])); }
    disconnect() {}
  });
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { value: vi.fn(), configurable: true });
  items.mockResolvedValueOnce(apiOk({ offset: 0, total: 2, items: [{ id: "one", episode_number: 1 }] }))
    .mockResolvedValueOnce(apiOk({ offset: 1, total: 2, items: [{ id: "playing", episode_number: 2 }] }));
  progress.mockResolvedValue(apiOk({ items: [] }));
  open();
  await screen.findByText(strings.player.episodePlaying);
  expect(progress).not.toHaveBeenCalled();
  act(() => reveal[1]());
  await waitFor(() => expect(progress).toHaveBeenCalledOnce());
  expect(progress).toHaveBeenCalledWith({ item_ids: ["playing"] }, expect.anything());
});

it("locates a playing episode past the first page, reads progress in batches and switches seasons", async () => {
  const scroll = vi.fn();
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { value: scroll, configurable: true });
  const episodes = Array.from({ length: 151 }, (_, index) => ({
    id: `episode-${index}`, episode_number: index + 1, title: `Title ${index}`,
  }));
  episodes[100] = { id: "playing", episode_number: 101, title: "Finale" };
  for (const offset of [0, 50, 100]) {
    items.mockResolvedValueOnce(apiOk({ offset, total: episodes.length, items: episodes.slice(offset, offset + 50) }));
  }
  items.mockResolvedValueOnce(apiOk({ offset: 0, total: 1, items: [
      { id: "new", episode_number: 1, title: "New season" },
    ] }));
  progress.mockImplementation(({ item_ids }: { item_ids: string[] }) => apiOk({ version: 1,
    items: item_ids.map(id => ({ media_item_id: id, snapshot: id === "episode-0" ? completed(id)
      : id === "episode-1" ? snapshot({ media_item_id: id, completed: false, position_seconds: 45, duration_seconds: 90, updated_at: 1 })
      : null })),
  }));
  const { onSelect } = open();
  expect(await screen.findByText(strings.player.episodePlaying)).toBeInTheDocument();
  expect(scroll).toHaveBeenCalledOnce();
  expect(screen.getByRole("button", { name: /Finale/ })).toHaveAttribute("aria-current", "true");
  expect(await screen.findByText(strings.player.episodeWatched)).toBeInTheDocument();
  expect(screen.getByRole("progressbar")).toHaveAttribute("value", "45");
  expect(items).toHaveBeenCalledTimes(3);
  expect(progress).toHaveBeenCalledTimes(3);
  for (const [index, offset] of [0, 50, 100].entries()) {
    expect(items).toHaveBeenNthCalledWith(index + 1, season.id,
      { offset, limit: 50, presentable_only: true }, expect.anything());
    expect(progress).toHaveBeenNthCalledWith(index + 1,
      { item_ids: episodes.slice(offset, offset + 50).map(item => item.id) }, expect.anything());
  }
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "s2" } });
  fireEvent.click(await screen.findByRole("button", { name: /New season/ }));
  expect(onSelect).toHaveBeenCalledWith("new");
  expect(screen.queryByText("Title 0")).not.toBeInTheDocument();
});

it("allows retry, shows empty seasons and restores focus on dismissal", async () => {
  items.mockRejectedValueOnce(new Error("offline")).mockResolvedValue(apiOk({ items: [], offset: 0, total: 0 }));
  const trigger = document.createElement("button");
  document.body.append(trigger);
  trigger.focus();
  const { onClose, unmount } = open();
  fireEvent.click(await screen.findByText(strings.error.generic, { exact: false }));
  expect(await screen.findByText(strings.player.noEpisodes)).toBeInTheDocument();
  fireEvent.keyDown(screen.getByRole("dialog"), { key: "Escape" });
  await waitFor(() => expect(onClose).toHaveBeenCalledOnce());
  unmount();
  expect(trigger).toHaveFocus();
  trigger.remove();
});

it("retries watch history independently and includes episode zero but skips missing and unnumbered files", async () => {
  items.mockResolvedValue(apiOk({ offset: 0, total: 3, items: [
    { id: "zero", episode_number: 0, title: "Special" },
    { id: "missing", episode_number: 1, title: "Missing", missing_since: 10 },
    { id: "extra", episode_number: null, title: "Extra" },
  ] }));
  progress.mockRejectedValueOnce(new Error("offline")).mockResolvedValue(apiOk({ version: 1, items: [
    { media_item_id: "zero", snapshot: completed("zero") },
  ] }));
  open();
  const retry = await screen.findByText(strings.player.progressUnavailable, { exact: false });
  expect(screen.getByText("Special")).toBeInTheDocument();
  expect(screen.queryByText("Missing")).toBeNull();
  expect(screen.queryByText("Extra")).toBeNull();
  retry.focus();
  fireEvent.click(retry);
  expect(await screen.findByText(strings.player.episodeWatched)).toBeInTheDocument();
  expect(screen.getByRole("button", { name: /Special/ })).toHaveFocus();
  expect(items).toHaveBeenCalledOnce();
  expect(progress).toHaveBeenCalledTimes(2);
});

it.each([true, false])("restores season focus only if the retry still owns it (%s)", async keepFocus => {
  seasons.mockRejectedValueOnce(new Error("offline"));
  items.mockResolvedValue(apiOk({ offset: 0, total: 0, items: [] }));
  open();
  const retry = await screen.findByText(strings.error.generic, { exact: false });
  retry.focus();
  fireEvent.click(retry);
  const close = screen.getByRole("button", { name: strings.player.close });
  if (!keepFocus) close.focus();
  await waitFor(() => expect(screen.getAllByRole("option")).toHaveLength(2));
  expect(keepFocus ? screen.getByRole("combobox") : close).toHaveFocus();
});

it.each([true, false])("focuses the first appended episode on the final page (progress available: %s)", async available => {
  items.mockResolvedValueOnce(apiOk({ offset: 0, total: 0, items: [] }))
    .mockResolvedValueOnce(apiOk({ offset: 0, total: 2, items: [{ id: "one", episode_number: 1 }] }))
    .mockResolvedValueOnce(apiOk({ offset: 1, total: 2, items: [{ id: "two", episode_number: 2, title: "Finale" }] }));
  if (available) {
    progress.mockImplementation(({ item_ids }: { item_ids: string[] }) => apiOk({
      version: 1, items: item_ids.map(media_item_id => ({ media_item_id, snapshot: null })),
    }));
  } else {
    progress.mockRejectedValue(new Error("offline"));
  }
  open();
  await screen.findByText(strings.player.noEpisodes);
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "s2" } });
  const more = await screen.findByText(strings.pagination.loadMore);
  more.focus();
  fireEvent.click(more);
  expect(await screen.findByRole("button", { name: /Finale/ })).toHaveFocus();
});
