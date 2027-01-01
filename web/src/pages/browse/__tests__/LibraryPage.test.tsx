import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import { acceptPlayback } from "@/lib/playback-cache";
import { homeKeys } from "@/lib/query-keys";
import { snapshot } from "@/features/player/__tests__/playback-snapshot";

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
  stripSearchParams,
} from "@tanstack/react-router";
import { LibraryPage } from "@/pages/browse/LibraryPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { authSession } from "@/test/mocks/auth";
import { useCurrentUser } from "@/hooks/use-auth";
import { strings } from "@/lib/strings";
import { BROWSE_PAGE_SIZE } from "@/hooks/use-browse";
import { browseSearchDefaults, validateLibrarySearch } from "@/lib/browse-search";
import { parseSearch, stringifySearch } from "@/lib/search-serialization";
import { RECENT_SORT } from "@/lib/browse-model";

const mocks = createClientMocks(clientRef.current!);

const listGetMock = mocks("libraries.list.get");
const browseListMock = mocks("browse.list.post");
const genresMock = mocks("genres.list.get");

const LIBRARIES = [
  makeLibrary({ id: "lib-movies", name: "Movies", item_count: 2 }),
  makeLibrary({ id: "lib-tv", name: "TV Shows", type: "tv", path: "/media/tv", item_count: 1 }),
];

beforeEach(() => {
  listGetMock.mockReset();
  browseListMock.mockReset();
  genresMock.mockReset();
  genresMock.mockResolvedValue(apiOk([]));
  listGetMock.mockResolvedValue(apiOk(LIBRARIES));
  // Default admin session for every test; the no-libraries tests override it.
  vi.mocked(useCurrentUser).mockReturnValue(authSession({ username: "alice", display_name: "Alice" }) as never);
});

// Mirrors the app's route nesting so the page's `useSearch` resolves.
function renderLibraryPage(initialPath = "/library") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const libraryRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/library",
    validateSearch: validateLibrarySearch,
    search: {
      middlewares: [stripSearchParams({ ...browseSearchDefaults(RECENT_SORT), library: "" })],
    },
    component: LibraryPage,
  });
  const adminStubRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/admin/libraries",
    component: () => <div>Admin dashboard stub</div>,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([shellRoute.addChildren([libraryRoute, adminStubRoute])]),
    ]),
    history: createMemoryHistory({ initialEntries: [initialPath] }),
    parseSearch,
    stringifySearch,
  });
  return { ...renderWithProvider(<RouterProvider router={router} />), router };
}

describe("LibraryPage", () => {
  it.each(["watched", "reset"])("clears a filtered card's cached progress after %s without more requests", async intent => {
    const id = "i1";
    const partial = { media_item_id: id, completed: false, position_seconds: 45, duration_seconds: 100, updated_at: 1 };
    browseListMock.mockResolvedValue(apiOk({
      items: [makeMovieEntry({ id, title: "Test Movie" })], limit: BROWSE_PAGE_SIZE, offset: 0, total: 1,
    }));
    const read = mocks("playback.items.playback_sync.get").mockReset();
    const launch = mocks("playback.items.playback_sync.post").mockReset();
    const { queryClient } = renderLibraryPage("/library?kind_in=movie");
    const loadHome = vi.fn(async () => ({ continue_watching: [{ id, position_seconds: 45, duration_seconds: 100 }] }));
    await act(async () => { await queryClient.fetchQuery({ queryKey: homeKeys.feed, queryFn: loadHome }); });
    expect(await screen.findByRole("progressbar")).toHaveAttribute("aria-valuenow", "45");
    act(() => { acceptPlayback(queryClient, id, { ...snapshot(null, 9), viewer_id: "other" }); });
    expect(screen.getByRole("progressbar")).toHaveAttribute("aria-valuenow", "45");
    const state = intent === "watched" ? { ...partial, completed: true, position_seconds: 100 } : null;
    act(() => { acceptPlayback(queryClient, id, { ...snapshot(state, 2), viewer_id: "u1" }); });
    expect(screen.queryByRole("progressbar")).toBeNull();
    act(() => { acceptPlayback(queryClient, id, { ...snapshot(partial, 1), viewer_id: "u1" }); });
    expect(screen.queryByRole("progressbar")).toBeNull();
    expect(loadHome).toHaveBeenCalledOnce();
    expect(browseListMock).toHaveBeenCalledOnce();
    expect(read).not.toHaveBeenCalled();
    expect(launch).not.toHaveBeenCalled();
  });

  it.each(["movie", "tv"] as const)("keeps %s scoped when filtering and can return to Libraries", async (section) => {
    listGetMock.mockResolvedValue(apiOk([...LIBRARIES, makeLibrary({ id: "archive", name: "Archive", type: section })]));
    browseListMock.mockResolvedValue(apiOk({ items: [], limit: BROWSE_PAGE_SIZE, offset: 0, total: 0 }));
    const { router } = renderLibraryPage(`/library?section=${section}`);
    fireEvent.click(await screen.findByRole("button", { name: strings.browse.filtersTitle }));
    const panel = within(await screen.findByRole("dialog", { name: strings.browse.filtersTitle }));
    expect(panel.queryByText(section === "movie" ? "TV Shows" : "Movies")).not.toBeInTheDocument();
    fireEvent.click(panel.getByRole("button", { name: `${strings.browse.filterLibrary}: Archive` }));
    await waitFor(() => expect(browseListMock).toHaveBeenLastCalledWith(expect.objectContaining({
      scope: { kind: "all" },
      filter: expect.objectContaining({ children: expect.arrayContaining([
        expect.objectContaining({ field: "kind", value: { type: "text_list", value: [section] } }),
        expect.objectContaining({ field: "library", value: { type: "text_list", value: ["archive"] } }),
      ]) }),
    }), { signal: expect.any(AbortSignal) }));
    expect(router.state.location.search).toMatchObject({ section, library_in: "archive" });
    fireEvent.keyDown(document, { key: "Escape" });
    fireEvent.click(await screen.findByRole("link", { name: strings.shell.nav.libraries }));
    await waitFor(() => expect(router.state.location.search).not.toHaveProperty("section"));
  });

  it("shows the loading state during initial load before items resolve", async () => {
    // Items never resolve — query stays in loading state.
    browseListMock.mockReturnValue(new Promise(() => {}));

    renderLibraryPage();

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

  it("offers the admin libraries action to an admin with no libraries", async () => {
    listGetMock.mockResolvedValue(apiOk([]));

    const { router } = renderLibraryPage();

    expect(await screen.findByText(strings.home.emptyTitle)).toBeInTheDocument();
    fireEvent.click(screen.getByRole("button", { name: strings.home.emptyAction }));
    await waitFor(() => expect(router.state.location.pathname).toBe("/admin/libraries"));
  });

  it("renders library name and item count from the browse query", async () => {
    browseListMock.mockResolvedValue(apiOk({
      items: [makeMovieEntry({ id: "i1", title: "Test Movie" })],
      limit: BROWSE_PAGE_SIZE,
      offset: 0,
      total: 2,
    }));

    renderLibraryPage();

    expect((await screen.findAllByText("Movies")).length).toBeGreaterThan(0);
    expect(await screen.findByText("2 items")).toBeInTheDocument();
    expect((await screen.findAllByText("Test Movie")).length).toBeGreaterThan(0);
    expect(browseListMock).toHaveBeenCalledWith(
      expect.objectContaining({ scope: { kind: "library", id: "lib-movies" } }),
      { signal: expect.any(AbortSignal) },
    );
  });

  it("switches to TV library and shows shows with listing episode counts", async () => {
    browseListMock.mockResolvedValue(apiOk({
      items: [
        makeTvEntry({
          show: makeShow({ id: "show-1", title: "Example Title", library_id: "lib-tv" }),
          episode_count: 6,
        }),
      ],
      total: 1,
      offset: 0,
      limit: BROWSE_PAGE_SIZE,
    }));

    renderLibraryPage("/library?library=lib-tv");

    await vi.waitFor(() => expect(browseListMock).toHaveBeenCalled());
    const example_title = await screen.findAllByText("Example Title", {}, { timeout: 3000 });
    expect(example_title.length).toBeGreaterThan(0);
    expect(screen.getByText("6 episodes")).toBeInTheDocument();
  });

  it.each([0, 1])("settles an empty page even if the concurrent count is %i", async (total) => {
    browseListMock.mockResolvedValue(apiOk({ items: [], limit: BROWSE_PAGE_SIZE, offset: 0, total }));

    renderLibraryPage();

    await screen.findByText("Nothing here yet");
  });

  it("shows Load more button when more items available", async () => {
    const items = Array.from({ length: BROWSE_PAGE_SIZE }, (_, i) => makeMovieEntry({ id: `item-${i}` }));
    browseListMock.mockResolvedValue(apiOk({ items, limit: BROWSE_PAGE_SIZE, offset: 0, total: 45 }));

    renderLibraryPage();

    expect(await screen.findByText("Load more")).toBeInTheDocument();
  });

  it("hides Load more on last page", async () => {
    browseListMock.mockResolvedValue(apiOk({
      items: [makeMovieEntry()],
      limit: BROWSE_PAGE_SIZE,
      offset: 0,
      total: 1,
    }));

    renderLibraryPage();

    await screen.findAllByText("Test Item");
    expect(screen.queryByText("Load more")).not.toBeInTheDocument();
  });

  it("shows error banner when items fetch fails", async () => {
    browseListMock.mockRejectedValue(new Error("network error"));

    renderLibraryPage();

    await screen.findByText("Something went wrong.");
    expect(screen.getByText("Try again")).toBeInTheDocument();
  });

  it("keeps the filter popover open while the filtered grid reloads", async () => {
    // The first page resolves; the reload after a filter change must not tear the
    // toolbar down (that closed the popover after every click).
    browseListMock.mockResolvedValue(
      apiOk({ items: [makeMovieEntry({ id: "a" })], limit: BROWSE_PAGE_SIZE, offset: 0, total: 1 }),
    );
    const { router } = renderLibraryPage("/library");
    await screen.findAllByText("Test Item");

    fireEvent.click(screen.getByRole("button", { name: strings.browse.filtersTitle }));
    const panel = await screen.findByRole("dialog", { name: strings.browse.filtersTitle });

    // A filter change refetches: the request never settles, so the grid stays
    // in its loading state and the toolbar must survive it.
    browseListMock.mockReturnValue(new Promise(() => {}));
    fireEvent.click(within(panel).getByRole("button", { name: strings.libraryTypes.movie }));

    await waitFor(() => {
      expect(new URLSearchParams(router.state.location.searchStr).get("kind_in")).toBe("movie");
    });
    expect(screen.getByRole("dialog", { name: strings.browse.filtersTitle })).toBeInTheDocument();
  });

  it("puts a chosen filter in the URL as one readable param", async () => {
    genresMock.mockResolvedValue(
      apiOk([
        {
          id: "01a06901-c784-7570-a952-34ab9e9ae72b",
          name: "Adventure",
          item_count: 3,
          image_url: null,
          created_at: 1,
          updated_at: 1,
        },
      ]),
    );
    browseListMock.mockResolvedValue(apiOk({ items: [], limit: BROWSE_PAGE_SIZE, offset: 0, total: 0 }));
    const { router } = renderLibraryPage("/library");
    await screen.findByRole("button", { name: strings.browse.filtersTitle });

    fireEvent.click(screen.getByRole("button", { name: strings.browse.filtersTitle }));
    const sheet = await screen.findByRole("dialog", { name: strings.browse.filtersTitle });
    fireEvent.click(await within(sheet).findByRole("button", { name: "Adventure" }));

    // `field_operator=value`, not a JSON blob — and the popover stays open so
    // the next criterion can be added without reopening it.
    await waitFor(() => {
      expect(router.state.location.searchStr).toBe(
        "?genre_in=01a06901-c784-7570-a952-34ab9e9ae72b",
      );
    });
    expect(screen.getByRole("dialog", { name: strings.browse.filtersTitle })).toBeInTheDocument();
  });

  it("writes only the browse state in use into the URL", async () => {
    const { router } = renderLibraryPage("/library?library=lib-movies");
    await screen.findByRole("button", { name: strings.library.listView });

    fireEvent.click(screen.getByRole("button", { name: strings.library.listView }));

    await waitFor(() => {
      // Only the chosen view and library; the untouched sort stays out of the URL.
      expect(router.state.location.searchStr).toBe("?library=lib-movies&view=list");
    });
  });

  it("writes params verbatim, without JSON quoting", async () => {
    const { router } = renderLibraryPage("/library");
    await screen.findByRole("button", { name: strings.library.sortBy });

    fireEvent.click(screen.getByRole("button", { name: strings.library.sortBy }));
    fireEvent.change(screen.getByLabelText(strings.browse.sortPrimary), {
      target: { value: "year" },
    });

    await waitFor(() => {
      expect(router.state.location.searchStr).toBe("?sort=year_desc");
    });
  });

  it("keeps a filter in the URL while in use and drops it when cleared", async () => {
    const { router } = renderLibraryPage("/library?kind_in=movie");

    await screen.findByText(strings.browse.filterTypeChip("Movies"));
    expect(new URLSearchParams(router.state.location.searchStr).get("kind_in")).toBe("movie");

    fireEvent.click(screen.getByRole("button", { name: strings.browse.clearAll }));

    await waitFor(() =>
      expect(new URLSearchParams(router.state.location.searchStr).has("kind_in")).toBe(false),
    );
  });

  it("loadMore triggers next page fetch", async () => {
    const page1 = Array.from({ length: BROWSE_PAGE_SIZE }, (_, i) => makeMovieEntry({ id: `item-${i}` }));
    browseListMock.mockResolvedValue(apiOk({ items: page1, limit: BROWSE_PAGE_SIZE, offset: 0, total: 45 }));

    renderLibraryPage();

    const loadMoreBtn = await screen.findByText("Load more");

    const page2 = [makeMovieEntry({ id: "page2-item" })];
    browseListMock.mockResolvedValue(apiOk({ items: page2, limit: BROWSE_PAGE_SIZE, offset: BROWSE_PAGE_SIZE, total: 45 }));

    fireEvent.click(loadMoreBtn);

    await vi.waitFor(() => {
      expect(browseListMock).toHaveBeenCalledWith(
        expect.objectContaining({ offset: BROWSE_PAGE_SIZE }),
        { signal: expect.any(AbortSignal) },
      );
    });
  });
});
