import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { LibraryPage } from "@/pages/browse/LibraryPage";
import { renderWithProvider } from "@/test/render-page";

vi.mock("@/lib/client", () => ({
  client: {
    libraries: {
      list: { get: vi.fn() },
      getById: { get: vi.fn() },
    },
  },
}));

import { client } from "@/lib/client";
import { apiOk } from "@/test/api";

const listGetMock = vi.mocked(client.libraries.list.get);
const getByIdMock = vi.mocked(client.libraries.getById.get);

const LIBRARIES = [
  {
    id: "lib-movies",
    name: "Movies",
    type: "movie",
    path: "/media/movies",
    last_scan_at: null,
    scan_status: "idle",
    item_count: 8,
    created_at: 0,
    updated_at: 0,
  },
  {
    id: "lib-tv",
    name: "TV Shows",
    type: "tv",
    path: "/media/tv",
    last_scan_at: null,
    scan_status: "idle",
    item_count: 0,
    created_at: 0,
    updated_at: 0,
  },
];

beforeEach(() => {
  listGetMock.mockReset();
  getByIdMock.mockReset();
  listGetMock.mockResolvedValue(apiOk(LIBRARIES));
  getByIdMock.mockResolvedValue(apiOk(LIBRARIES[1]));
});

// Mirrors the app's route nesting (router.ts) so the page's
// `useSearch({ from: "/auth-guard/shell/library" })` resolves.
function renderLibraryPage(initialPath = "/library") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const libraryRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/library",
    validateSearch: (search: Record<string, unknown>) => ({
      library: typeof search.library === "string" ? search.library : "",
      sort: search.sort === "recent" || search.sort === "title" || search.sort === "year" ? search.sort : "recent",
      view: search.view === "list" ? "list" : "grid",
    }),
    component: LibraryPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([libraryRoute])])]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("LibraryPage", () => {
  it("renders the default library grid with its items", async () => {
    renderLibraryPage();

    // The library name appears in the switcher pill and the page heading.
    expect((await screen.findAllByText("Movies")).length).toBeGreaterThan(0);
    expect(await screen.findByText("8 items")).toBeInTheDocument();
    expect(await screen.findByText("Example Title")).toBeInTheDocument();
  });

  it("switches libraries via the search param", async () => {
    renderLibraryPage("/library?library=lib-tv");

    expect((await screen.findAllByText("TV Shows")).length).toBeGreaterThan(0);
    expect(await screen.findByText("Example Title — Season 3, Episode 1")).toBeInTheDocument();
  });
});
