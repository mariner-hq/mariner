import { describe, expect, it, vi } from "vitest";
import { screen, within } from "@testing-library/react";
import { renderWithProvider } from "@/test/render-page";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { PosterCard } from "@/components/media/PosterCard";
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

describe("PosterCard", () => {
  it("renders the title and year meta", () => {
    renderWithProvider(<PosterCard item={mockItems[0]} />);

    // The title appears twice: the meta line under the art and the hover overlay.
    expect(screen.getAllByText("The Silent Void")).toHaveLength(2);
    expect(screen.getByText("2023")).toBeInTheDocument();
  });

  it("renders a Mariner-mark placeholder when the item has no artwork", () => {
    const item = { ...mockItems[0], poster_url: null };
    const { container } = renderWithProvider(<PosterCard item={item} />);

    // No <img> when there is no art — the placeholder frame renders instead.
    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(container.querySelector("svg")).toBeInTheDocument();
    expect(screen.getAllByText("The Silent Void")).toHaveLength(2);
  });

  it("renders the title and overview inside the hover overlay", () => {
    renderWithProvider(<PosterCard item={mockItems[0]} onPlay={vi.fn()} />);

    // The play button is the overlay's only interactive child — its parent
    // is the scrim that carries the title + overview summary.
    const overlay = screen.getByRole("button", { name: "Play The Silent Void" }).parentElement;
    expect(overlay).not.toBeNull();
    if (overlay) {
      expect(within(overlay).getByText("The Silent Void")).toBeInTheDocument();
      expect(within(overlay).getByText(/A lone cartographer/)).toBeInTheDocument();
    }
  });

  it("keeps the center overlay hover-only — no focus-within reveal", () => {
    renderWithProvider(<PosterCard item={mockItems[0]} onPlay={vi.fn()} />);

    const overlay = screen.getByRole("button", { name: "Play The Silent Void" }).parentElement;
    expect(overlay).not.toBeNull();
    if (overlay) {
      expect(overlay.className).toContain("group-hover");
      expect(overlay.className).not.toContain("group-focus-within");
    }
  });

  it("fires the click handler when the art button is activated", () => {
    const onSelect = vi.fn();
    renderWithProvider(<PosterCard item={mockItems[0]} onClick={onSelect} />);

    // The whole-card button navigates to detail — its name says so, unlike
    // the hover play button which actually starts playback.
    screen.getByRole("button", { name: "Open The Silent Void details" }).click();
    expect(onSelect).toHaveBeenCalledTimes(1);
  });

  it("forces a uniform aspect via the aspect prop, overriding the media-derived one", () => {
    // A TV episode (season_id set) defaults to the wide video aspect; an
    // explicit aspect prop overrides it so a mixed grid (favorites) can render
    // every card at the same movie-poster shape.
    const episode = { ...mockItems[0], season_id: "s-1" };
    const { container } = renderWithProvider(<PosterCard item={episode} aspect="aspect-2/3" />);

    const artFrame = container.querySelector(".relative.mb-2");
    expect(artFrame?.className).toContain("aspect-2/3");
    expect(artFrame?.className).not.toContain("aspect-video");
  });

  it("renders the localized 'Episode N' fallback for an unnamed episode", () => {
    // The empty-title "unnamed" marker: providers omit names for many
    // non-English series and the API surfaces it as a null title.
    const episode = { ...mockItems[0], title: null, season_id: "s-1", episode_number: 7 };
    renderWithProvider(<PosterCard item={episode} />);

    // The fallback appears in the meta line under the art + the hover overlay.
    expect(screen.getAllByText(strings.show.episodeTitle(7))).toHaveLength(2);
  });

  it("renders a server-resolved poster without fetching the season or show", async () => {
    const seasonGet = api("shows.seasons.getById.get");
    const showGet = api("shows.getById.get");
    // A home-feed payload (favorites rail): art is final, never re-walked.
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

    renderWithProvider(<PosterCard item={episode} />);

    const img = await screen.findByRole("img");
    expect(img).toHaveAttribute("src", "/api/v1/shows/show-1/images/poster");
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });

  it("does not open season/show requests when the server resolved an art-less chain", () => {
    const seasonGet = api("shows.seasons.getById.get");
    const showGet = api("shows.getById.get");
    const episode = {
      ...mockItems[0],
      season_id: "s-1",
      poster_url: null,
      art_chain_resolved: true,
    };
    // The mocks are shared module state — clear earlier tests' calls.
    seasonGet.mockClear();
    showGet.mockClear();

    renderWithProvider(<PosterCard item={episode} />);

    expect(screen.queryByRole("img")).not.toBeInTheDocument();
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });

  it("falls back to the season poster for an episode without art", async () => {
    const seasonGet = api("shows.seasons.getById.get");
    const showGet = api("shows.getById.get");
    seasonGet.mockResolvedValue(
      apiOk({
        season: {
          id: "s-1",
          show_id: "show-1",
          season_number: 1,
          poster_url: "https://season-poster.jpg",
          backdrop_url: "https://season-backdrop.jpg",
          created_at: 1,
          updated_at: 1,
        },
        show: { id: "show-1", title: "The Show" },
      }),
    );
    const episode = { ...mockItems[0], season_id: "s-1", poster_url: null };

    renderWithProvider(<PosterCard item={episode} />);

    const img = await screen.findByRole("img");
    expect(img).toHaveAttribute("src", "https://season-poster.jpg");
    // The season has art — the show is never fetched.
    expect(showGet).not.toHaveBeenCalled();
  });
});
