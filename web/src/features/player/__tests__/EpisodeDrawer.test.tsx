import { fireEvent, screen, waitFor } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";
import { EpisodeDrawer } from "@/features/player/components/EpisodeDrawer";
import { strings } from "@/lib/strings";
import { apiOk } from "@/test/api";
import { renderWithProvider } from "@/test/render-page";

const api = vi.hoisted(() => ({
  seasons: vi.fn(),
  items: vi.fn(),
  progress: vi.fn(),
}));
vi.mock("@/lib/client", () => ({
  client: {
    shows: { seasons: { get: api.seasons, items: { get: api.items } } },
    playback: { playback_sync: { snapshots: { post: api.progress } } },
  },
}));

const season = { id: "s1", show_id: "show", season_number: 1, created_at: 0, updated_at: 0, needs_review: false };
const other = { ...season, id: "s2", season_number: 2 };

function open() {
  const onSelect = vi.fn();
  const onClose = vi.fn();
  api.seasons.mockResolvedValue(apiOk([season, other]));
  const utils = renderWithProvider(
    <EpisodeDrawer currentId="playing" currentSeason={season} showId="show" onSelect={onSelect} onClose={onClose} />,
  );
  return { onSelect, onClose, ...utils };
}

afterEach(() => {
  vi.resetAllMocks();
  Reflect.deleteProperty(HTMLElement.prototype, "scrollIntoView");
});

it("locates a playing episode past the first page, reads progress in batches and switches seasons", async () => {
  const scroll = vi.fn();
  Object.defineProperty(HTMLElement.prototype, "scrollIntoView", { value: scroll, configurable: true });
  api.items
    .mockResolvedValueOnce(apiOk({ offset: 0, total: 3, items: [
      { id: "first", episode_number: 1, title: "Pilot" },
      { id: "second", episode_number: 2, title: "Middle" },
    ] }))
    .mockResolvedValueOnce(apiOk({ offset: 2, total: 3, items: [
      { id: "playing", episode_number: 3, title: "Finale" },
    ] }))
    .mockResolvedValueOnce(apiOk({ offset: 0, total: 1, items: [
      { id: "new", episode_number: 1, title: "New season" },
    ] }));
  api.progress.mockResolvedValue(apiOk({ items: [
    { media_item_id: "first", snapshot: { state: { completed: true } } },
    { media_item_id: "second", snapshot: { state: { completed: false, position_seconds: 45, duration_seconds: 90 } } },
  ] }));
  const { onSelect } = open();
  expect(await screen.findByText(strings.player.episodePlaying)).toBeInTheDocument();
  expect(scroll).toHaveBeenCalledOnce();
  expect(screen.getByRole("button", { name: /Finale/ })).toHaveAttribute("aria-current", "true");
  expect(await screen.findByText(strings.player.episodeWatched)).toBeInTheDocument();
  expect(screen.getByRole("progressbar")).toHaveAttribute("value", "45");
  expect(api.progress).toHaveBeenCalledWith({ item_ids: ["first", "second"] }, expect.anything());
  fireEvent.change(screen.getByRole("combobox"), { target: { value: "s2" } });
  fireEvent.click(await screen.findByRole("button", { name: /New season/ }));
  expect(onSelect).toHaveBeenCalledWith("new");
  expect(screen.queryByText("Pilot")).not.toBeInTheDocument();
});

it("allows retry, shows empty seasons and restores focus on dismissal", async () => {
  api.items.mockRejectedValueOnce(new Error("offline")).mockResolvedValue(apiOk({ items: [], offset: 0, total: 0 }));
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
