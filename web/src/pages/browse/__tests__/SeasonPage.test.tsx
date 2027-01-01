import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { SeasonPage } from "../SeasonPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { makeItem, makeUser } from "@/test/factories";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const seasonGetMock = mocks("shows.seasons.getById.get");
const seasonItemsMock = mocks("shows.seasons.items.get");
const showGetMock = mocks("shows.getById.get");
const showsListMock = mocks("shows.related.get");
const authMeMock = mocks("auth.me.get");
const providersGetMock = mocks("admin.metadata.providers.get");

const SEASON = {
  id: "season-1",
  show_id: "show-1",
  season_number: 1,
  name: "Season One",
  overview: "The crew survives the ring.",
  poster_url: null,
  created_at: 1,
  updated_at: 1,
};
const SHOW_SUMMARY = { id: "show-1", title: "Example Title" };

beforeEach(() => {
  seasonGetMock.mockReset();
  seasonItemsMock.mockReset();
  showGetMock.mockReset();
  showsListMock.mockReset();
  authMeMock.mockReset();
  providersGetMock.mockReset();
  authMeMock.mockResolvedValue(apiOk(makeUser({ is_admin: false })));
  providersGetMock.mockResolvedValue(
    apiOk({ names: ["TVDB"], defaults: { movie: null, tv: "TVDB" } }),
  );
});

function renderSeasonPage(id = "season-1") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const seasonRoute = createRoute({ getParentRoute: () => shellRoute, path: "/season/$id", component: SeasonPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([seasonRoute])])]),
    history: createMemoryHistory({ initialEntries: [`/season/${id}`] }),
    defaultNotFoundComponent: () => null,
  });
  return { ...renderWithProvider(<RouterProvider router={router} />), router };
}

describe("SeasonPage", () => {
  it.each([101, 201])("reaches all %i episodes even with tied numbers", async total => {
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));
    const rows = Array.from({ length: total }, (_, i) =>
      makeItem({ id: `e${i}`, title: `Show ${i}`, episode_number: 1 }));
    for (let offset = 0; offset < total; offset += 100) {
      seasonItemsMock.mockResolvedValueOnce(apiOk({ items: rows.slice(offset, offset + 100), total, offset, limit: 100 }));
    }
    renderSeasonPage();
    for (let offset = 100; offset < total; offset += 100) {
      fireEvent.click(await screen.findByText(strings.pagination.loadMore));
      expect((await screen.findAllByText(`Show ${offset}`)).length).toBeGreaterThan(0);
    }
    expect(screen.getAllByText("Show 0").length).toBeGreaterThan(0);
    expect(screen.queryByText(strings.pagination.loadMore)).toBeNull();
  });

  it("distinguishes a failed episode read from an empty season", async () => {
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));
    seasonItemsMock.mockRejectedValueOnce(new Error("offline"))
      .mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 100 }));
    renderSeasonPage();
    const retry = await screen.findByText(strings.error.retry);
    expect(screen.queryByText(strings.library.emptyBody)).toBeNull();
    fireEvent.click(retry);
    expect(await screen.findByText(strings.library.emptyBody)).toBeInTheDocument();
  });

  it("renders the season's info and its episodes", async () => {
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));
    seasonItemsMock.mockResolvedValue(
      apiOk({ items: [makeItem({ id: "ep-1", title: "Pilot", episode_number: 1, runtime: 45 })], total: 1, offset: 0, limit: 100 }),
    );

    renderSeasonPage();

    expect(await screen.findByRole("heading", { name: "Season One" })).toBeInTheDocument();
    expect(screen.getByText(SEASON.overview)).toBeInTheDocument();
    expect((await screen.findAllByText("Pilot")).length).toBeGreaterThan(0);
    expect(screen.getByText(new RegExp(strings.detail.episodeNumber(1, 1)))).toBeInTheDocument();
    expect(screen.getByText(strings.show.episodesCount(1))).toBeInTheDocument();
    // Play resolves to the season's first episode (like the show page).
    expect(screen.getByRole("button", { name: strings.detail.play })).toBeInTheDocument();
  });

  it("renders season-number and unnamed-episode fallbacks for a keyless show", async () => {
    seasonGetMock.mockResolvedValue(
      apiOk({
        season: { ...SEASON, name: null },
        show: SHOW_SUMMARY,
        cast: [],
        crew: [],
        trailers: [],
        genres: [],
      }),
    );
    seasonItemsMock.mockResolvedValue(
      apiOk({
        items: [makeItem({ id: "ep-2", title: null, episode_number: 2 })],
        total: 1,
        offset: 0,
        limit: 100,
      }),
    );

    renderSeasonPage();

    expect(
      (await screen.findAllByText(strings.show.seasonMeta(1))).length,
    ).toBeGreaterThan(0);
    expect(
      (await screen.findAllByText(strings.show.episodeTitle(2))).length,
    ).toBeGreaterThan(0);
  });

  it("links back to the show", async () => {
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));

    const { router } = renderSeasonPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.show.backToShow("Example Title") }));

    await vi.waitFor(() => {
      expect(router.state.location.pathname).toBe("/show/show-1");
    });
  });

  it("shows the pending-review badge for an ambiguous season match", async () => {
    seasonGetMock.mockResolvedValue(
      apiOk({
        season: { ...SEASON, needs_review: true },
        show: SHOW_SUMMARY,
        cast: [],
        crew: [],
        trailers: [],
        genres: [],
      }),
    );
    seasonItemsMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 100 }));

    renderSeasonPage();

    expect(await screen.findByText(strings.detail.needsReviewBadge)).toBeInTheDocument();
  });

  it("shows the not-found state when the season is missing", async () => {
    seasonGetMock.mockRejectedValue({ code: "not_found", message: "Not found" });

    renderSeasonPage("missing-season");

    expect(await screen.findByText(strings.season.notFound)).toBeInTheDocument();
  });

  it("falls back to the show's poster for episodes without art", async () => {
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));
    seasonItemsMock.mockResolvedValue(
      apiOk({ items: [makeItem({ id: "ep-1", title: "Pilot", episode_number: 1 })], total: 1, offset: 0, limit: 100 }),
    );
    showGetMock.mockResolvedValue(
      apiOk({
        show: {
          id: "show-1",
          library_id: "lib-1",
          title: "Example Title",
          poster_url: "https://show-poster.example.jpg",
          created_at: 1,
          updated_at: 1,
        },
        seasons: [],
      }),
    );

    renderSeasonPage();

    // The episode card's art (img alt = episode title) uses the show's poster.
    expect(await screen.findByRole("img", { name: "Pilot" })).toHaveAttribute(
      "src",
      "https://show-poster.example.jpg",
    );
  });

  it("renders a More like this row of other shows in the same library", async () => {
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));
    seasonItemsMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 100 }));
    showGetMock.mockResolvedValue(
      apiOk({
        show: {
          id: "show-1",
          library_id: "lib-tv",
          title: "Example Title",
          poster_url: null,
          created_at: 1,
          updated_at: 1,
        },
        seasons: [],
      }),
    );
    showsListMock.mockResolvedValue(
      apiOk([
        { id: "show-9", library_id: "lib-tv", title: "Another Show", created_at: 1, updated_at: 1 },
        { id: "show-1", library_id: "lib-tv", title: "Example Title", created_at: 1, updated_at: 1 },
      ]),
    );

    renderSeasonPage();

    expect(await screen.findByRole("heading", { name: strings.detail.related })).toBeInTheDocument();
    expect(screen.getAllByText("Another Show").length).toBeGreaterThan(0);
  });

  it("opens the admin show metadata fix dialog from the season hero for admins", async () => {
    authMeMock.mockResolvedValue(apiOk(makeUser({ is_admin: true })));
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));
    showGetMock.mockResolvedValue(apiOk({ show: { ...SHOW_SUMMARY, library_id: "lib-tv" }, seasons: [], cast: [], crew: [], trailers: [], companies: [], genres: [] }));
    seasonItemsMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 100 }));
    showsListMock.mockResolvedValue(apiOk([]));

    renderSeasonPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.healthReal.fixMetadata }));
    expect(
      await screen.findByRole("dialog", { name: strings.admin.healthReal.fixMetadata }),
    ).toBeInTheDocument();
  });

  it("hides the metadata fix action for non-admins", async () => {
    seasonGetMock.mockResolvedValue(apiOk({ season: SEASON, show: SHOW_SUMMARY, cast: [], crew: [], trailers: [], genres: [] }));
    showGetMock.mockResolvedValue(apiOk({ show: { ...SHOW_SUMMARY, library_id: "lib-tv" }, seasons: [], cast: [], crew: [], trailers: [], companies: [], genres: [] }));
    seasonItemsMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 100 }));
    showsListMock.mockResolvedValue(apiOk([]));

    renderSeasonPage();

    await screen.findByRole("heading", { name: "Season One" });
    expect(
      screen.queryByRole("button", { name: strings.admin.healthReal.fixMetadata }),
    ).not.toBeInTheDocument();
  });
});
