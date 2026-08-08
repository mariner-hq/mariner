import { beforeEach, describe, expect, it, vi } from "vitest";
import { screen } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary } from "@/test/factories";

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
import { LibraryPage } from "@/pages/browse/LibraryPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";

const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("libraries.list.get");
const getByIdMock = mocks("libraries.getById.get");

const LIBRARIES = [
  makeLibrary({ id: "lib-movies", name: "Movies", item_count: 8 }),
  makeLibrary({ id: "lib-tv", name: "TV Shows", type: "tv", path: "/media/tv", item_count: 0 }),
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
    expect(await screen.findByText("The Silent Void")).toBeInTheDocument();
  });

  it("switches libraries via the search param", async () => {
    renderLibraryPage("/library?library=lib-tv");

    expect((await screen.findAllByText("TV Shows")).length).toBeGreaterThan(0);
    expect(await screen.findByText("The Expanse — Season 3, Episode 1")).toBeInTheDocument();
  });
});
