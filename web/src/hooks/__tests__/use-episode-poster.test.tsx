import { beforeEach, describe, expect, it, vi } from "vitest";
import { waitFor } from "@testing-library/react";
import { renderHookWithProvider } from "@/test/render-page";
import { createClientMockShape, createClientMocksFromRef } from "@/test/mocks/client";
import { apiOk } from "@/test/api";
import { useEpisodeArt, useEpisodePoster } from "@/hooks/use-episode-poster";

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

const seasonWithArt = {
  season: {
    id: "s1",
    show_id: "show-1",
    season_number: 1,
    poster_url: "https://season-poster.jpg",
    backdrop_url: "https://season-backdrop.jpg",
    created_at: 1,
    updated_at: 1,
  },
  show: { id: "show-1", title: "The Show" },
};

const showWithArt = {
  seasons: [],
  show: {
    id: "show-1",
    title: "The Show",
    poster_url: "https://show-poster.jpg",
    backdrop_url: "https://show-backdrop.jpg",
    library_id: "lib-tv",
    created_at: 1,
    updated_at: 1,
  },
};

beforeEach(() => {
  seasonGet.mockReset();
  showGet.mockReset();
});

describe("useEpisodeArt", () => {
  it("resolves the episode's own art; the backdrop chain still walks the season when the episode lacks a backdrop", async () => {
    seasonGet.mockResolvedValue(apiOk(seasonWithArt));

    const { result } = renderHookWithProvider(() =>
      useEpisodeArt({ poster_url: "https://episode-poster.jpg", season_id: "s1" }),
    );

    // Poster: the episode's own. Backdrop: the episode has none, so the
    // season (which has one) supplies it — that requires the season fetch.
    await waitFor(() => expect(result.current.backdrop).toBe("https://season-backdrop.jpg"));
    expect(result.current.poster).toBe("https://episode-poster.jpg");
    expect(seasonGet).toHaveBeenCalledWith("s1");
    expect(showGet).not.toHaveBeenCalled();
  });

  it("falls back to the season poster/backdrop when the episode has none", async () => {
    seasonGet.mockResolvedValue(apiOk(seasonWithArt));

    const { result } = renderHookWithProvider(() => useEpisodeArt({ poster_url: null, season_id: "s1" }));

    await waitFor(() => expect(result.current.poster).toBe("https://season-poster.jpg"));
    expect(result.current.backdrop).toBe("https://season-backdrop.jpg");
    expect(seasonGet).toHaveBeenCalledWith("s1");
    // The season has both art kinds — the show is never fetched.
    expect(showGet).not.toHaveBeenCalled();
  });

  it("falls back to the show art when both episode and season lack it", async () => {
    seasonGet.mockResolvedValue(
      apiOk({ ...seasonWithArt, season: { ...seasonWithArt.season, poster_url: null, backdrop_url: null } }),
    );
    showGet.mockResolvedValue(apiOk(showWithArt));

    const { result } = renderHookWithProvider(() => useEpisodeArt({ poster_url: null, season_id: "s1" }));

    await waitFor(() => expect(result.current.poster).toBe("https://show-poster.jpg"));
    expect(result.current.backdrop).toBe("https://show-backdrop.jpg");
    expect(seasonGet).toHaveBeenCalledWith("s1");
    expect(showGet).toHaveBeenCalledWith("show-1");
  });

  it("uses the resolved poster as the backdrop's last resort", async () => {
    seasonGet.mockResolvedValue(
      apiOk({ ...seasonWithArt, season: { ...seasonWithArt.season, poster_url: null, backdrop_url: null } }),
    );
    showGet.mockResolvedValue(
      apiOk({ ...showWithArt, show: { ...showWithArt.show, backdrop_url: null } }),
    );

    const { result } = renderHookWithProvider(() => useEpisodeArt({ poster_url: null, season_id: "s1" }));

    // The show has a poster but no backdrop — the backdrop falls back to it.
    await waitFor(() => expect(result.current.backdrop).toBe("https://show-poster.jpg"));
    expect(result.current.poster).toBe("https://show-poster.jpg");
  });

  it("returns null without any fetch for non-episodes without art", () => {
    const { result } = renderHookWithProvider(() => useEpisodeArt({ poster_url: null }));

    expect(result.current.poster).toBeNull();
    expect(result.current.backdrop).toBeNull();
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });

  it("never fetches for server-resolved home payloads — missing art is final", () => {
    // /home resolves the episode → season → show chain server-side and marks
    // the item; an art-less episode here means nothing exists up the chain.
    const { result } = renderHookWithProvider(() =>
      useEpisodeArt({ poster_url: null, backdrop_url: null, season_id: "s1", art_chain_resolved: true }),
    );

    expect(result.current.poster).toBeNull();
    expect(result.current.backdrop).toBeNull();
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });

  it("renders the server-resolved poster without walking the chain again", () => {
    // The home payload carries the show's poster (as its artwork-cache route)
    // — the client must not re-fetch the season to discover it.
    const { result } = renderHookWithProvider(() =>
      useEpisodeArt({
        poster_url: "/api/v1/shows/show-1/images/poster",
        backdrop_url: null,
        season_id: "s1",
        art_chain_resolved: true,
      }),
    );

    expect(result.current.poster).toBe("/api/v1/shows/show-1/images/poster");
    // ADR-068: the backdrop mirrors the resolved poster as its last resort.
    expect(result.current.backdrop).toBe("/api/v1/shows/show-1/images/poster");
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });
});

describe("useEpisodePoster", () => {
  it("returns the episode's own poster (the season may still be fetched for the backdrop chain)", async () => {
    seasonGet.mockResolvedValue(apiOk(seasonWithArt));

    const { result } = renderHookWithProvider(() =>
      useEpisodePoster({ poster_url: "https://episode-poster.jpg", season_id: "s1" }),
    );

    await waitFor(() => expect(result.current).toBe("https://episode-poster.jpg"));
  });

  it("returns null without any fetch for non-episodes without art", () => {
    const { result } = renderHookWithProvider(() => useEpisodePoster({ poster_url: null }));

    expect(result.current).toBeNull();
    expect(seasonGet).not.toHaveBeenCalled();
    expect(showGet).not.toHaveBeenCalled();
  });
});
