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
import { ShowDetailPage } from "../ShowDetailPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { makeUser } from "@/test/factories";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const showGetMock = mocks("shows.getById.get");
const seasonItemsMock = mocks("shows.seasons.items.get");
const showsListMock = mocks("shows.related.get");
const authMeMock = mocks("auth.me.get");
const providersGetMock = mocks("admin.metadata.providers.get");

const SHOW = {
  id: "show-1",
  library_id: "lib-tv",
  title: "Example Title",
  year: 2015,
  content_rating: "TV-14",
  overview: "A crew hunts for answers across the solar system.",
  poster_url: null,
  created_at: 1,
  updated_at: 1,
};
const SEASONS = [
  { id: "season-1", show_id: "show-1", season_number: 1, name: "Season One", overview: "The first season.", poster_url: null, created_at: 1, updated_at: 1 },
  { id: "season-2", show_id: "show-1", season_number: 2, created_at: 1, updated_at: 1 },
];

beforeEach(() => {
  showGetMock.mockReset();
  seasonItemsMock.mockReset();
  showsListMock.mockReset();
  authMeMock.mockReset();
  providersGetMock.mockReset();
  authMeMock.mockResolvedValue(apiOk(makeUser({ is_admin: false })));
  providersGetMock.mockResolvedValue(
    apiOk({ names: ["TVDB"], defaults: { movie: null, tv: "TVDB" } }),
  );
  seasonItemsMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 100 }));
  showsListMock.mockResolvedValue(apiOk([]));
});

function renderShowDetailPage(id = "show-1") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const showRoute = createRoute({ getParentRoute: () => shellRoute, path: "/show/$id", component: ShowDetailPage });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([showRoute])])]),
    history: createMemoryHistory({ initialEntries: [`/show/${id}`] }),
    defaultNotFoundComponent: () => null,
  });
  return { ...renderWithProvider(<RouterProvider router={router} />), router };
}

describe("ShowDetailPage", () => {
  it("shows a loading skeleton while the show fetch is in flight", async () => {
    showGetMock.mockReturnValue(new Promise(() => {}));

    renderShowDetailPage();

    await vi.waitFor(() => {
      expect(document.querySelectorAll(".animate-pulse").length).toBeGreaterThan(0);
    });
  });

  it("renders the show's info and a season card per season", async () => {
    showGetMock.mockResolvedValue(apiOk({ show: SHOW, seasons: SEASONS, cast: [], crew: [], trailers: [], companies: [], genres: [] }));

    renderShowDetailPage();

    expect(await screen.findByRole("heading", { name: "Example Title" })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.collections.addToCollection })).toBeInTheDocument();
    expect(screen.getByText(SHOW.overview)).toBeInTheDocument();
    // Meta line shows the season count; the detail endpoint returns season
    // summaries, not an episode count.
    expect(screen.getByText(/2 Seasons/)).toBeInTheDocument();
    expect(screen.getByRole("heading", { name: strings.show.seasonsLabel })).toBeInTheDocument();
    expect(screen.getByText("Season One")).toBeInTheDocument();
    expect(screen.getByText("The first season.")).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.show.seasonMeta(2) })).toBeInTheDocument();
  });

  it("shows the pending-review badge for an ambiguous show match", async () => {
    showGetMock.mockResolvedValue(
      apiOk({
        show: { ...SHOW, needs_review: true },
        seasons: SEASONS,
        cast: [],
        crew: [],
        trailers: [],
        companies: [],
        genres: [],
      }),
    );

    renderShowDetailPage();

    expect(await screen.findByText(strings.detail.needsReviewBadge)).toBeInTheDocument();
  });

  it("navigates to the season page when a season card is clicked", async () => {
    showGetMock.mockResolvedValue(apiOk({ show: SHOW, seasons: SEASONS, cast: [], crew: [], trailers: [], companies: [], genres: [] }));

    const { router } = renderShowDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.show.seasonMeta(1) }));

    await vi.waitFor(() => {
      expect(router.state.location.pathname).toBe("/season/season-1");
    });
  });

  it("falls back to the show's poster for seasons without art", async () => {
    showGetMock.mockResolvedValue(
      apiOk({ show: { ...SHOW, poster_url: "https://show-poster.example.jpg" }, seasons: SEASONS, cast: [], crew: [], trailers: [], companies: [], genres: [] }),
    );

    renderShowDetailPage();

    // The title poster and both seasons share the same source. The backdrop
    // stays neutral unless there is actual landscape artwork.
    await vi.waitFor(() => {
      expect(
        Array.from(document.querySelectorAll("img")).filter(
          (img) => img.getAttribute("src") === "https://show-poster.example.jpg",
        ),
      ).toHaveLength(3);
    });
  });

  it("renders a More like this row of other shows in the same library", async () => {
    showGetMock.mockResolvedValue(apiOk({ show: SHOW, seasons: SEASONS, cast: [], crew: [], trailers: [], companies: [], genres: [] }));
    showsListMock.mockResolvedValue(
      apiOk([
        { id: "show-9", library_id: "lib-tv", title: "Another Show", created_at: 1, updated_at: 1 },
        { id: "show-1", library_id: "lib-tv", title: "Example Title", created_at: 1, updated_at: 1 },
      ]),
    );

    renderShowDetailPage();

    expect(await screen.findByRole("heading", { name: strings.detail.related })).toBeInTheDocument();
    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Another Show").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Example Title").length).toBe(1);
  });

  it("shows the not-found state when the show is missing", async () => {
    showGetMock.mockRejectedValue({ code: "not_found", message: "Not found" });

    renderShowDetailPage("missing-show");

    expect(await screen.findByText(strings.show.notFound)).toBeInTheDocument();
  });

  it("opens the admin metadata fix dialog from the show hero for admins", async () => {
    authMeMock.mockResolvedValue(apiOk(makeUser({ is_admin: true })));
    showGetMock.mockResolvedValue(apiOk({ show: SHOW, seasons: SEASONS, cast: [], crew: [], trailers: [], companies: [], genres: [] }));

    renderShowDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.admin.healthReal.fixMetadata }));
    expect(
      await screen.findByRole("dialog", { name: strings.admin.healthReal.fixMetadata }),
    ).toBeInTheDocument();
  });

  it("hides the metadata fix action for non-admins", async () => {
    showGetMock.mockResolvedValue(apiOk({ show: SHOW, seasons: SEASONS, cast: [], crew: [], trailers: [], companies: [], genres: [] }));

    renderShowDetailPage();

    await screen.findByRole("heading", { name: "Example Title" });
    expect(
      screen.queryByRole("button", { name: strings.admin.healthReal.fixMetadata }),
    ).not.toBeInTheDocument();
  });
});
