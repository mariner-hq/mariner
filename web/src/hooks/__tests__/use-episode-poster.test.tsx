import { beforeEach, describe, expect, it, vi } from "vitest";
import { waitFor } from "@testing-library/react";
import { renderHookWithProvider } from "@/test/render-page";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { useEpisodePoster } from "@/hooks/use-episode-poster";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

const api = createClientMocksFromRef(clientRef);
const seasonGet = api("shows.seasons.getById.get");
const showGet = api("shows.getById.get");

const seasonWithPoster = {
  season: {
    id: "s1",
    show_id: "show-1",
    season_number: 1,
    poster_url: "https://season-poster.jpg",
    created_at: 1,
    updated_at: 1,
  },
  show: { id: "show-1", title: "The Show" },
};

const showWithPoster = {
  seasons: [],
  show: {
    id: "show-1",
    title: "The Show",
    poster_url: "https://show-poster.jpg",
    library_id: "lib-tv",
    created_at: 1,
    updated_at: 1,
  },
};

beforeEach(() => {
  seasonGet.mockReset();
  showGet.mockReset();
});

describe("useEpisodePoster", () => {
  it("returns the episode's own poster without any fetch", () => {
    const { result } = renderHookWithProvider(() =>
      useEpisodePoster({ poster_url: "https://episode-poster.jpg", season_id: "s1" }),
    );

    expect(result.current).toBe("https://episode-poster.jpg");
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });

  it("falls back to the season poster when the episode has none", async () => {
    seasonGet.mockResolvedValue(apiOk(seasonWithPoster));

    const { result } = renderHookWithProvider(() => useEpisodePoster({ poster_url: null, season_id: "s1" }));

    await waitFor(() => expect(result.current).toBe("https://season-poster.jpg"));
    expect(seasonGet).toHaveBeenCalledWith("s1");
    // The season has art — the show is never fetched.
    expect(showGet).not.toHaveBeenCalled();
  });

  it("falls back to the show poster when both episode and season lack art", async () => {
    seasonGet.mockResolvedValue(apiOk({ ...seasonWithPoster, season: { ...seasonWithPoster.season, poster_url: null } }));
    showGet.mockResolvedValue(apiOk(showWithPoster));

    const { result } = renderHookWithProvider(() => useEpisodePoster({ poster_url: null, season_id: "s1" }));

    await waitFor(() => expect(result.current).toBe("https://show-poster.jpg"));
    expect(seasonGet).toHaveBeenCalledWith("s1");
    expect(showGet).toHaveBeenCalledWith("show-1");
  });

  it("returns null without any fetch for non-episodes without art", () => {
    const { result } = renderHookWithProvider(() => useEpisodePoster({ poster_url: null }));

    expect(result.current).toBeNull();
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });
});
