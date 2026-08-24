import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen } from "@testing-library/react";

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeLibrary, makeMovieEntry, makeShow, makeTvEntry } from "@/test/factories";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

vi.mock("@/hooks/use-auth", () => ({
  useCurrentUser: vi.fn(),
  useLogout: () => ({ mutate: vi.fn(), isPending: false }),
}));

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
import { authSession } from "@/test/mocks/auth";
import { useCurrentUser } from "@/hooks/use-auth";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("libraries.list.get");
const getByIdMock = mocks("libraries.getById.get");
const itemsGetMock = mocks("libraries.items.get");
const showsGetMock = mocks("libraries.shows.get");

const ITEMS_PER_PAGE = 20;

const LIBRARIES = [
  makeLibrary({ id: "lib-movies", name: "Movies", item_count: 2 }),
  makeLibrary({ id: "lib-tv", name: "TV Shows", type: "tv", path: "/media/tv", item_count: 1 }),
];

beforeEach(() => {
  listGetMock.mockReset();
  getByIdMock.mockReset();
  itemsGetMock.mockReset();
  showsGetMock.mockReset();
  listGetMock.mockResolvedValue(apiOk(LIBRARIES));
  // Default admin session for every test; the no-libraries tests override it.
  vi.mocked(useCurrentUser).mockReturnValue(authSession({ username: "alice", display_name: "Alice" }) as never);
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
  it("shows the loading state during initial load before items resolve", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));
    // Items never resolve — query stays in loading state.
    itemsGetMock.mockReturnValue(new Promise(() => {}));

    renderLibraryPage();

    // The poster-grid skeleton should appear while items are loading.
    await vi.waitFor(() => {
      expect(document.querySelectorAll(".animate-pulse").length).toBeGreaterThan(0);
    });
  });

  it("shows the empty state instead of the skeleton when the account has no libraries", async () => {
    vi.mocked(useCurrentUser).mockReturnValue(
      authSession({ username: "viewer", display_name: undefined, is_admin: false }) as never,
    );
    listGetMock.mockResolvedValue(apiOk([]));

    renderLibraryPage();

    expect(await screen.findByText(strings.library.emptyNoLibrariesTitle)).toBeInTheDocument();
    expect(screen.getByText(strings.library.emptyNoLibrariesBody)).toBeInTheDocument();
    // Standard users get no CTA — and crucially no lingering skeleton.
    expect(screen.queryByText(strings.library.emptyAction)).not.toBeInTheDocument();
    expect(document.querySelectorAll(".animate-pulse").length).toBe(0);
  });

  it("offers the setup action to an admin with no libraries", async () => {
    listGetMock.mockResolvedValue(apiOk([]));

    renderLibraryPage();

    expect(await screen.findByText(strings.home.emptyTitle)).toBeInTheDocument();
    expect(screen.getByText(strings.home.emptyAction)).toBeInTheDocument();
  });

  it("renders library name and item count from real API", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));
    itemsGetMock.mockResolvedValue(apiOk({
      items: [makeMovieEntry({ id: "i1", title: "Test Movie" })],
      limit: ITEMS_PER_PAGE,
      offset: 0,
      total: 2,
    }));

    renderLibraryPage();

    expect((await screen.findAllByText("Movies")).length).toBeGreaterThan(0);
    expect(await screen.findByText("2 items")).toBeInTheDocument();
    expect((await screen.findAllByText("Test Movie")).length).toBeGreaterThan(0);
  });

  it("switches to TV library and shows shows with derived episode counts", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[1]));
    itemsGetMock.mockResolvedValue(apiOk({
      items: [
        makeTvEntry({
          show: makeShow({ id: "show-1", title: "Example Title", library_id: "lib-tv" }),
          seasons: [{ season: { season_number: 1 }, episodes: [makeMovieEntry({ id: "e1" }).item, makeMovieEntry({ id: "e2" }).item, makeMovieEntry({ id: "e3" }).item, makeMovieEntry({ id: "e4" }).item, makeMovieEntry({ id: "e5" }).item, makeMovieEntry({ id: "e6" }).item] }],
        }),
      ],
      total: 1,
      offset: 0,
      limit: 20,
    }));

    renderLibraryPage("/library?library=lib-tv");

    // Wait for the library switch and items query to resolve.
    await vi.waitFor(() => expect(itemsGetMock).toHaveBeenCalled());
    const example_title = await screen.findAllByText("Example Title", {}, { timeout: 3000 });
    expect(example_title.length).toBeGreaterThan(0);
    expect(screen.getByText("6 episodes")).toBeInTheDocument();
  });

  it("shows empty state when library has no items", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));
    itemsGetMock.mockResolvedValue(apiOk({ items: [], limit: ITEMS_PER_PAGE, offset: 0, total: 0 }));

    renderLibraryPage();

    await screen.findByText("Nothing here yet");
  });

  it("shows Load more button when more items available", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));
    const items = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeMovieEntry({ id: `item-${i}` }));
    itemsGetMock.mockResolvedValue(apiOk({ items, limit: ITEMS_PER_PAGE, offset: 0, total: 45 }));

    renderLibraryPage();

    expect(await screen.findByText("Load more")).toBeInTheDocument();
  });

  it("hides Load more on last page", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));
    itemsGetMock.mockResolvedValue(apiOk({
      items: [makeMovieEntry()],
      limit: ITEMS_PER_PAGE,
      offset: 0,
      total: 1,
    }));

    renderLibraryPage();

    // Wait for items to render, then verify "Load more" is absent.
    await screen.findAllByText("Test Item");
    expect(screen.queryByText("Load more")).not.toBeInTheDocument();
  });

  it("shows error banner when items fetch fails", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));
    itemsGetMock.mockRejectedValue(new Error("network error"));

    renderLibraryPage();

    await screen.findByText("Something went wrong.");
    expect(screen.getByText("Try again")).toBeInTheDocument();
  });

  it("loadMore triggers next page fetch", async () => {
    getByIdMock.mockResolvedValue(apiOk(LIBRARIES[0]));
    const page1 = Array.from({ length: ITEMS_PER_PAGE }, (_, i) => makeMovieEntry({ id: `item-${i}` }));
    itemsGetMock.mockResolvedValue(apiOk({ items: page1, limit: ITEMS_PER_PAGE, offset: 0, total: 45 }));

    renderLibraryPage();

    const loadMoreBtn = await screen.findByText("Load more");

    // Set up the second page response before clicking.
    const page2 = [makeMovieEntry({ id: "page2-item" })];
    itemsGetMock.mockResolvedValue(apiOk({ items: page2, limit: ITEMS_PER_PAGE, offset: ITEMS_PER_PAGE, total: 45 }));

    fireEvent.click(loadMoreBtn);

    await vi.waitFor(() => {
      expect(itemsGetMock).toHaveBeenCalledWith(
        LIBRARIES[0].id,
        expect.objectContaining({ offset: ITEMS_PER_PAGE }),
      );
    });
  });
});
