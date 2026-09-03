import { describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { ContinueWatchingCard } from "@/components/media/ContinueWatchingCard";
import { mockItems } from "@/lib/mock";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const api = createClientMocksFromRef(clientRef);

describe("ContinueWatchingCard", () => {
  it("renders the title and year when nothing is in progress", () => {
    renderWithProvider(<ContinueWatchingCard item={mockItems[0]} />);

    expect(screen.getByText("The Silent Void")).toBeInTheDocument();
    expect(screen.getByText("2023")).toBeInTheDocument();
  });

  it("renders the progress bar and time-remaining meta while in progress", () => {
    renderWithProvider(<ContinueWatchingCard item={mockItems[0]} progress={0.9} />);

    expect(screen.getByRole("progressbar")).toBeInTheDocument();
    expect(screen.getByText("12m left")).toBeInTheDocument();
  });

  it("fires the play handler from the hover overlay", () => {
    const onPlay = vi.fn();
    renderWithProvider(<ContinueWatchingCard item={mockItems[0]} progress={0.5} onPlay={onPlay} />);

    screen.getByRole("button", { name: /Play/ }).click();
    expect(onPlay).toHaveBeenCalledTimes(1);
  });

  it("labels an in-progress card with a continue pill when play is available", () => {
    renderWithProvider(<ContinueWatchingCard item={mockItems[0]} progress={0.5} onPlay={vi.fn()} />);

    // The pill is a decorative cue over the hover play button (aria-hidden,
    // hover/focus-revealed) — it exists for sighted users, never for AT.
    const pill = screen.getByText(strings.home.continueAction);
    expect(pill).toHaveAttribute("aria-hidden", "true");
  });

  it("renders the localized 'Episode N' fallback for an unnamed episode", () => {
    // Continue-watching is file-level, so unnamed episodes surface here — the
    // empty-title marker renders the localized fallback instead of a blank.
    const episode = { ...mockItems[0], title: null, episode_number: 12 };
    renderWithProvider(<ContinueWatchingCard item={episode} />);

    expect(screen.getByText(strings.show.episodeTitle(12))).toBeInTheDocument();
  });

  it("falls back to the show poster when an episode and its season lack art", async () => {
    const seasonGet = api("shows.seasons.getById.get");
    const showGet = api("shows.getById.get");
    seasonGet.mockResolvedValue(
      apiOk({
        season: {
          id: "s-1",
          show_id: "show-1",
          season_number: 1,
          poster_url: null,
          created_at: 1,
          updated_at: 1,
        },
        show: { id: "show-1", title: "The Show" },
      }),
    );
    showGet.mockResolvedValue(
      apiOk({
        seasons: [],
        show: {
          id: "show-1",
          title: "The Show",
          poster_url: "https://show-poster.jpg",
          library_id: "lib-tv",
          created_at: 1,
          updated_at: 1,
        },
      }),
    );
    const episode = { ...mockItems[0], season_id: "s-1", poster_url: null };

    renderWithProvider(<ContinueWatchingCard item={episode} />);

    const img = await screen.findByRole("img");
    expect(img).toHaveAttribute("src", "https://show-poster.jpg");
  });
});
