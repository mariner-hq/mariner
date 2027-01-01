import { beforeEach, describe, expect, it, vi } from "vitest";
import { act, fireEvent, screen, waitFor } from "@testing-library/react";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { listingContext } from "@/hooks/use-listing-visit";
import { makeMovieEntry, makeMusicEntry, makePerson, makeShow, makeTvEntry } from "@/test/factories";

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
import { SearchPage } from "@/pages/browse/SearchPage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";

const mocks = createClientMocks(clientRef.current!);
const searchMock = mocks("search.list.get");

// Mirrors the app's route nesting so `useSearch({ from: "/auth-guard/shell/search" })` resolves.
function renderSearchPage(initialPath: string, opener: string | null = null) {
  const rootRoute = createRootRoute({ component: Outlet, beforeLoad: listingContext });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const searchRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/search",
    validateSearch: (search: Record<string, unknown>) => ({
      q: typeof search.q === "string" ? search.q : "",
      filter:
        search.filter === "movie" || search.filter === "tv" || search.filter === "music" || search.filter === "people"
          ? search.filter
          : "all",
    }),
    component: SearchPage,
  });
  // Stub target so card clicks can be asserted end-to-end.
  const showStubRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/show/$id",
    component: () => <div>Show page stub</div>,
  });
  // The page the palette was opened from — closing must land back here.
  const libraryStubRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/library",
    component: () => <div>Library page stub</div>,
  });
  const homeStubRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/",
    component: () => <div>Home page stub</div>,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      authGuardRoute.addChildren([
        shellRoute.addChildren([homeStubRoute, searchRoute, showStubRoute, libraryStubRoute]),
      ]),
    ]),
    history: opener
      ? createMemoryHistory({ initialEntries: [opener, initialPath], initialIndex: 1 })
      : createMemoryHistory({ initialEntries: [initialPath] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  searchMock.mockReset();
});

describe("SearchPage", () => {
  it("leaves unmatched results in normal search without a filter toggle", async () => {
    searchMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20, people: [] }));
    renderSearchPage("/search?q=example");
    await waitFor(() =>
      expect(searchMock).toHaveBeenCalledWith({ q: "example", limit: 20, offset: 0 }, { signal: expect.any(AbortSignal) }),
    );
    expect(
      screen.queryByRole("button", { name: strings.browse.filterUnmatched }),
    ).not.toBeInTheDocument();
  });

  it("prompts for a query when none is given", async () => {
    renderSearchPage("/search");

    expect(await screen.findByText(strings.search.promptTitle)).toBeInTheDocument();
    expect(searchMock).not.toHaveBeenCalled();
  });

  it("submits the search form when the magnifier is clicked", async () => {
    renderSearchPage("/search");

    const button = await screen.findByRole("button", { name: strings.shell.searchLabel });
    const form = button.closest("form");
    expect(form).toHaveAttribute("role", "search");

    const onSubmit = vi.fn();
    form?.addEventListener("submit", onSubmit);
    fireEvent.click(button);

    expect(onSubmit).toHaveBeenCalledOnce();
  });

  it("debounces typed input, then shows the API results", async () => {
    searchMock.mockResolvedValue(
      apiOk({ items: [makeMovieEntry({ id: "item-1", title: "Example Title" })], total: 1, offset: 0, limit: 20, people: [] }),
    );

    renderSearchPage("/search");
    const input = await screen.findByRole("searchbox", { name: strings.shell.searchLabel });
    fireEvent.change(input, { target: { value: "matrix" } });

    // The API query is debounced 300ms — nothing fires synchronously.
    expect(searchMock).not.toHaveBeenCalled();
    await waitFor(() => expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0));
    expect(searchMock).toHaveBeenCalledWith({ q: "matrix", limit: 20, offset: 0 }, { signal: expect.any(AbortSignal) });
  });

  it("fires immediately on direct navigation with a query", async () => {
    searchMock.mockResolvedValue(
      apiOk({ items: [makeMovieEntry({ id: "item-1", title: "Example Title" })], total: 1, offset: 0, limit: 20, people: [] }),
    );

    renderSearchPage("/search?q=matrix");

    expect((await screen.findAllByText("Example Title")).length).toBeGreaterThan(0);
  });

  it("surfaces a did-you-mean suggestion and retries with it on click", async () => {
    searchMock.mockResolvedValue(
      apiOk({
        items: [makeMovieEntry({ id: "item-1", title: "Example Title" })],
        total: 1,
        offset: 0,
        limit: 20,
        people: [],
        suggestion: "avatar",
      }),
    );

    renderSearchPage("/search?q=aavtra");
    expect((await screen.findAllByText("Example Title")).length).toBeGreaterThan(0);

    const suggestion = await screen.findByRole("button", { name: "avatar" });
    fireEvent.click(suggestion);

    await waitFor(() => expect(searchMock).toHaveBeenCalledWith({ q: "avatar", limit: 20, offset: 0 }, { signal: expect.any(AbortSignal) }));
  });

  it("shows the empty state when nothing matches", async () => {
    searchMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20, people: [] }));

    renderSearchPage("/search?q=zzzz");

    expect(await screen.findByText(strings.search.noResults)).toBeInTheDocument();
  });

  it("shows skeleton placeholders while the search is loading", async () => {
    searchMock.mockReturnValue(new Promise(() => {}));

    renderSearchPage("/search?q=matrix");
    await screen.findByRole("searchbox", { name: strings.shell.searchLabel });

    expect(document.querySelectorAll(".animate-pulse").length).toBeGreaterThan(0);
  });

  it("shows the error state when the search fails", async () => {
    searchMock.mockResolvedValue({
      data: undefined,
      error: { code: "internal", message: "boom" },
      response: new Response(),
    });

    renderSearchPage("/search?q=matrix");

    expect(await screen.findByText(strings.error.generic)).toBeInTheDocument();
    searchMock.mockResolvedValue(apiOk({
      items: [makeMovieEntry({ id: "retry", title: "Recovered" })], offset: 0, limit: 20, total: 1, people: [],
    }));
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));
    await screen.findAllByText("Recovered");
    expect(searchMock).toHaveBeenCalledTimes(2);
  });

  it("retains people and offers an explicit retry after a failed series refresh", async () => {
    const data = apiOk({
      items: [], offset: 0, limit: 20, total: 0,
      people: [makePerson({ id: "p1", name: "Ahmed Hassan", credit_count: 4 })],
    });
    searchMock.mockResolvedValueOnce(data).mockRejectedValueOnce(new Error("offline")).mockResolvedValue(data);
    const { queryClient } = renderSearchPage("/search?q=ahmed&filter=people");
    await screen.findAllByText("Ahmed Hassan");
    await act(async () => { await queryClient.refetchQueries(); });
    const retry = await screen.findByRole("button", { name: strings.error.retry });
    expect(screen.getAllByText("Ahmed Hassan").length).toBeGreaterThan(0);
    fireEvent.click(retry);
    await waitFor(() => expect(searchMock).toHaveBeenCalledTimes(3));
    await waitFor(() => expect(screen.queryByRole("button", { name: strings.error.retry })).toBeNull());
  });

  it("media tabs filter the loaded results client-side — no new request", async () => {
    searchMock.mockResolvedValue(
      apiOk({
        items: [
          makeTvEntry({ show: makeShow({ id: "show-1", title: "Dab Show" }) }),
          makeMovieEntry({ id: "movie-1", title: "Example Title" }),
          makeMusicEntry({ id: "track-1", title: "Dab Track" }),
        ],
        total: 3,
        offset: 0,
        limit: 20,
        people: [],
      }),
    );

    renderSearchPage("/search?q=dab");
    await screen.findAllByText("Example Title");
    expect(searchMock).toHaveBeenCalledTimes(1);

    fireEvent.click(screen.getByRole("tab", { name: strings.search.filterMovies }));
    await waitFor(() => expect(screen.queryAllByText("Dab Show").length).toBe(0));
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    expect(screen.queryAllByText("Dab Track").length).toBe(0);

    fireEvent.click(screen.getByRole("tab", { name: strings.search.filterTv }));
    await waitFor(() => expect(screen.getAllByText("Dab Show").length).toBeGreaterThan(0));
    expect(screen.queryAllByText("Example Title").length).toBe(0);

    expect(screen.queryByRole("tab", { name: strings.search.filterMusic })).not.toBeInTheDocument();

    // One request served every tab — switching never refetched.
    expect(searchMock).toHaveBeenCalledTimes(1);
  });

  it("people tab shows person cards from the same request — no refetch", async () => {
    searchMock.mockResolvedValue(
      apiOk({
        items: [makeMovieEntry({ id: "item-1", title: "Example Title" })],
        people: [makePerson({ id: "p1", name: "Ahmed Hassan", credit_count: 4 })],
        total: 1,
        offset: 0,
        limit: 20,
      }),
    );

    renderSearchPage("/search?q=ahmed");
    await screen.findAllByText("Example Title");

    fireEvent.click(screen.getByRole("tab", { name: strings.search.filterPeople }));

    expect(await screen.findByText("Ahmed Hassan")).toBeInTheDocument();
    expect(screen.getByText(strings.person.credits(4))).toBeInTheDocument();
    // The people tab shares the "all" cache entry — switching costs no request.
    expect(searchMock).toHaveBeenCalledTimes(1);
  });

  it("people tab shows the empty state when no people match", async () => {
    searchMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20, people: [] }));

    renderSearchPage("/search?q=zzz&filter=people");

    expect(await screen.findByText(strings.search.noResults)).toBeInTheDocument();
  });

  it("shows the tab-specific empty state when the active tab has no matches", async () => {
    // 25 movies give hasMore=true, but the TV tab has zero shows: while pages
    // remain, don't claim "no results" — offer load-more instead, and only say
    // "No TV Shows found" once the list is exhausted.
    const movie = (i: number) => makeMovieEntry({ id: `movie-${i}`, title: `Movie ${i}` });
    const all = Array.from({ length: 25 }, (_, i) => movie(i));
    searchMock.mockImplementation(async (params: { offset: number }) => {
      return apiOk({
        items: all.slice(params.offset, params.offset + 20),
        total: 25,
        offset: params.offset,
        limit: 20,
        people: [],
      });
    });

    renderSearchPage("/search?q=movie&filter=tv");

    expect(
      await screen.findByText(strings.search.noResultsTabYet(strings.search.filterTv)),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: strings.pagination.loadMore }),
    ).toBeInTheDocument();

    // Exhausted: the definitive empty state, with the Show-all-results CTA.
    fireEvent.click(screen.getByRole("button", { name: strings.pagination.loadMore }));
    expect(
      await screen.findByText(strings.search.noResultsTab(strings.search.filterTv)),
    ).toBeInTheDocument();
    expect(
      screen.queryByRole("button", { name: strings.pagination.loadMore }),
    ).not.toBeInTheDocument();

    // The CTA returns to All — served by the same cached query, no refetch.
    fireEvent.click(screen.getByRole("button", { name: strings.search.showAllResults }));
    await waitFor(() => expect(screen.getAllByText("Movie 0").length).toBeGreaterThan(0));
    expect(searchMock).toHaveBeenCalledTimes(2);
  });

  it("all tab hints at people when only people match", async () => {
    searchMock.mockResolvedValue(
      apiOk({
        items: [],
        total: 0,
        offset: 0,
        limit: 20,
        people: [makePerson({ id: "p1", name: "Ahmed Hassan", credit_count: 3 })],
      }),
    );

    renderSearchPage("/search?q=ahmed");

    expect(await screen.findByText(strings.search.noMediaFound)).toBeInTheDocument();
    expect(screen.getByText(strings.search.noMediaFoundBody(1))).toBeInTheDocument();

    // The CTA jumps to the People tab — same cached query, no new request.
    fireEvent.click(screen.getByRole("button", { name: strings.search.viewPeople }));
    expect(await screen.findByText("Ahmed Hassan")).toBeInTheDocument();
    expect(searchMock).toHaveBeenCalledTimes(1);
  });

  it("people tab shows the tab-specific empty state when only items match", async () => {
    searchMock.mockResolvedValue(
      apiOk({
        items: [makeMovieEntry({ id: "item-1", title: "Example Title" })],
        total: 1,
        offset: 0,
        limit: 20,
        people: [],
      }),
    );

    renderSearchPage("/search?q=dab&filter=people");

    expect(
      await screen.findByText(strings.search.noResultsTab(strings.search.filterPeople)),
    ).toBeInTheDocument();
    expect(
      screen.getByRole("button", { name: strings.search.showAllResults }),
    ).toBeInTheDocument();
    expect(searchMock).toHaveBeenCalledTimes(1);
  });

  it("renders a show result as a unified card that opens the show page", async () => {
    searchMock.mockResolvedValue(
      apiOk({
        items: [makeTvEntry({ show: makeShow({ id: "show-1", title: "Example Title", year: 2021 }) })],
        total: 1,
        offset: 0,
        limit: 20,
        people: [],
      }),
    );

    renderSearchPage("/search?q=storm");

    fireEvent.click(
      await screen.findByRole("button", { name: strings.itemActions.openDetails("Example Title") }),
    );

    expect(await screen.findByText("Show page stub")).toBeInTheDocument();
  });

  it("renders as a labelled modal overlay with a dismissible backdrop", async () => {
    searchMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20, people: [] }));

    renderSearchPage("/search?q=matrix");

    // The palette is a labelled dialog, not a full-page route body.
    expect(await screen.findByRole("dialog", { name: strings.search.label })).toBeInTheDocument();
    expect(screen.getByRole("button", { name: strings.common.close })).toBeInTheDocument();
  });

  it("closes on a single outside click even after switching tabs", async () => {
    // Tab switches are filters on an open palette, so they replace the history
    // entry; otherwise one backdrop click only pops the last tab.
    searchMock.mockResolvedValue(
      apiOk({
        items: [makeMovieEntry({ id: "movie-1", title: "Example Title" })],
        total: 1,
        offset: 0,
        limit: 20,
        people: [],
      }),
    );

    renderSearchPage("/search?q=dab", "/library");
    await screen.findAllByText("Example Title");

    fireEvent.click(screen.getByRole("tab", { name: strings.search.filterMovies }));
    fireEvent.click(screen.getByRole("tab", { name: strings.search.filterTv }));
    fireEvent.click(screen.getByRole("tab", { name: strings.search.filterAll }));

    fireEvent.click(screen.getByRole("button", { name: strings.common.close }));

    expect(await screen.findByText("Library page stub")).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: strings.search.label })).not.toBeInTheDocument();
  });

  it("closes home when a deep-linked palette has no page to return to", async () => {
    searchMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: 20, people: [] }));

    renderSearchPage("/search?q=matrix");
    fireEvent.click(await screen.findByRole("button", { name: strings.common.close }));

    // No opener in the stack: dismiss rather than walking the user out of the app.
    expect(await screen.findByText("Home page stub")).toBeInTheDocument();
    expect(screen.queryByRole("dialog", { name: strings.search.label })).not.toBeInTheDocument();
  });
});
