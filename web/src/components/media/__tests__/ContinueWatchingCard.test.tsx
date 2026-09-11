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

    expect(screen.getByText("Example Title")).toBeInTheDocument();
    expect(screen.getByText("2023")).toBeInTheDocument();
  });

  it("renders the progress bar and time-remaining meta while in progress", () => {
    renderWithProvider(<ContinueWatchingCard item={mockItems[0]} progress={0.9} />);

    expect(screen.getByRole("progressbar")).toBeInTheDocument();
    expect(screen.getByText("12m left")).toBeInTheDocument();
  });

  it("labels an up-next episode with its show and season/episode context", () => {
    const upNext = { ...mockItems[0], title: "Breakage", year: 2008 };
    renderWithProvider(
      <ContinueWatchingCard item={upNext} context="Example Title · S2E5" onClick={vi.fn()} />,
    );

    // The context line replaces the year / time-left meta; the episode title
    // stays the card's title, and no progress bar is drawn (nothing watched).
    expect(screen.getByText("Breakage")).toBeInTheDocument();
    expect(screen.getByText("Example Title · S2E5")).toBeInTheDocument();
    expect(screen.queryByText("2008")).not.toBeInTheDocument();
    expect(screen.queryByRole("progressbar")).not.toBeInTheDocument();
    // The context is part of the accessible name, not visual-only.
    expect(
      screen.getByRole("button", { name: "Open Example Title · S2E5 · Breakage details" }),
    ).toBeInTheDocument();
  });

  it("fires the play handler from the hover overlay", () => {
    const onPlay = vi.fn();
    renderWithProvider(<ContinueWatchingCard item={mockItems[0]} progress={0.5} onPlay={onPlay} />);

    screen.getByRole("button", { name: /Play/ }).click();
    expect(onPlay).toHaveBeenCalledTimes(1);
  });

  it("keeps a single play affordance — no continue pill on hover", () => {
    renderWithProvider(<ContinueWatchingCard item={mockItems[0]} progress={0.5} onPlay={vi.fn()} />);

    // The old bottom-right "Continue" pill is gone; the progress bar and the
    // hover play button are the only resume affordances. Asserted against the
    // literal copy (the string was removed with the pill) — this is the
    // regression token that the second affordance never came back.
    expect(screen.queryByText("Continue")).not.toBeInTheDocument();
    expect(screen.getByRole("button", { name: /Play/ })).toBeInTheDocument();
    expect(screen.getByRole("progressbar")).toBeInTheDocument();
  });

  it("renders the localized 'Episode N' fallback for an unnamed episode", () => {
    // Continue-watching is file-level, so unnamed episodes surface here — the
    // empty-title marker renders the localized fallback instead of a blank.
    const episode = { ...mockItems[0], title: null, episode_number: 12 };
    renderWithProvider(<ContinueWatchingCard item={episode} />);

    expect(screen.getByText(strings.show.episodeTitle(12))).toBeInTheDocument();
  });

  it("renders the server-resolved poster without fetching the season or show", async () => {
    const seasonGet = api("shows.seasons.getById.get");
    const showGet = api("shows.getById.get");
    // A home-feed payload: the server already walked the episode → season →
    // show chain and stamped `art_chain_resolved` — the card renders the
    // resolved art and must not open either follow-up request.
    const episode = {
      ...mockItems[0],
      season_id: "s-1",
      poster_url: "/api/v1/shows/show-1/images/poster",
      backdrop_url: null,
      art_chain_resolved: true,
    };
    // The mocks are shared module state — clear earlier tests' calls.
    seasonGet.mockClear();
    showGet.mockClear();

    renderWithProvider(<ContinueWatchingCard item={episode} />);

    const img = await screen.findByRole("img");
    expect(img).toHaveAttribute("src", "/api/v1/shows/show-1/images/poster");
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });

  it("does not open season/show requests when the server resolved an art-less chain", () => {
    const seasonGet = api("shows.seasons.getById.get");
    const showGet = api("shows.getById.get");
    // Nothing up the chain has art — the payload says so, so the card shows
    // the missing-art placeholder instead of walking a chain already walked.
    const episode = {
      ...mockItems[0],
      season_id: "s-1",
      poster_url: null,
      backdrop_url: null,
      art_chain_resolved: true,
    };
    // The mocks are shared module state — clear earlier tests' calls.
    seasonGet.mockClear();
    showGet.mockClear();

    renderWithProvider(<ContinueWatchingCard item={episode} />);

    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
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
