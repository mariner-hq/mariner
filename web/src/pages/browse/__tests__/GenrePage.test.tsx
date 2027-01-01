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
import { GenrePage } from "../GenrePage";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { makeMovieEntry } from "@/test/factories";
import { strings } from "@/lib/strings";
import { DEFAULT_SORT } from "@/lib/browse-model";
import { validateBrowseSearch } from "@/lib/browse-search";
import { BROWSE_PAGE_SIZE } from "@/hooks/use-browse";

const mocks = createClientMocks(clientRef.current!);
const genreGetMock = mocks("genres.getById.get");
const browseListMock = mocks("browse.list.post");
const genresListMock = mocks("genres.list.get");

const GENRE = { id: "g-1", key: "science_fiction", name: "Science Fiction", item_count: 1, created_at: 1, updated_at: 1 };
const PAGE_SIZE = BROWSE_PAGE_SIZE;

beforeEach(() => {
  genreGetMock.mockReset();
  browseListMock.mockReset();
  genresListMock.mockReset();
  genresListMock.mockResolvedValue(apiOk([]));
  // Default: a settled empty genre list so error tests fail only where intended.
  browseListMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: PAGE_SIZE }));
});

function renderGenrePage(id = "g-1") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const genreRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/genre/$id",
    validateSearch: (search: Record<string, unknown>) => validateBrowseSearch(search, DEFAULT_SORT),
    component: GenrePage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([genreRoute])])]),
    history: createMemoryHistory({ initialEntries: [`/genre/${id}`] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("GenrePage", () => {
  it("renders the title-cased genre name, count, and its items", async () => {
    genreGetMock.mockResolvedValue(apiOk(GENRE));
    browseListMock.mockResolvedValue(
      apiOk({ items: [makeMovieEntry({ id: "item-1", title: "Example Title" })], total: 1, offset: 0, limit: PAGE_SIZE }),
    );

    renderGenrePage();

    expect(await screen.findByRole("heading", { name: "Science Fiction" })).toBeInTheDocument();
    expect(screen.getByText(strings.genre.items(1))).toBeInTheDocument();
    // The title renders both in the hover overlay and under the art.
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
    expect(browseListMock).toHaveBeenCalledWith(
      expect.objectContaining({ scope: { kind: "genre", id: "g-1" } }),
      { signal: expect.any(AbortSignal) },
    );
  });

  it("loads the next page of items", async () => {
    genreGetMock.mockResolvedValue(apiOk(GENRE));
    browseListMock
      .mockResolvedValueOnce(
        apiOk({ items: Array.from({ length: PAGE_SIZE }, (_, i) => makeMovieEntry({ id: `p1-${i}`, title: `Page One ${i}` })), total: PAGE_SIZE + 1, offset: 0, limit: PAGE_SIZE }),
      )
      .mockResolvedValueOnce(
        apiOk({ items: [makeMovieEntry({ id: "p2-0", title: "Second Page Item" })], total: PAGE_SIZE + 1, offset: PAGE_SIZE, limit: PAGE_SIZE }),
      );

    renderGenrePage();

    const loadMore = await screen.findByRole("button", { name: strings.pagination.loadMore });
    fireEvent.click(loadMore);

    await vi.waitFor(() => {
      expect(browseListMock).toHaveBeenCalledTimes(2);
    });
    expect(browseListMock).toHaveBeenLastCalledWith(
      expect.objectContaining({ offset: PAGE_SIZE }),
      { signal: expect.any(AbortSignal) },
    );
    expect((await screen.findAllByText("Second Page Item")).length).toBeGreaterThan(0);
  });

  it("shows the not-found state when the genre is missing", async () => {
    genreGetMock.mockRejectedValue({ code: "not_found", message: "Not found" });

    renderGenrePage("missing-genre");

    expect(await screen.findByText(strings.genre.notFound)).toBeInTheDocument();
  });

  it("shows an error state with retry when the items fetch fails", async () => {
    genreGetMock.mockResolvedValue(apiOk(GENRE));
    browseListMock.mockRejectedValue({ code: "internal", message: "database unavailable" });

    renderGenrePage();

    expect(await screen.findByRole("alert")).toHaveTextContent(strings.error.generic);
    expect(screen.getByRole("button", { name: strings.error.retry })).toBeInTheDocument();
  });

  it("recovers from an items fetch error via retry", async () => {
    genreGetMock.mockResolvedValue(apiOk(GENRE));
    browseListMock.mockRejectedValueOnce({ code: "internal", message: "database unavailable" });

    renderGenrePage();

    await screen.findByRole("alert");
    browseListMock.mockResolvedValueOnce(
      apiOk({ items: [makeMovieEntry({ id: "item-1", title: "Recovered" })], total: 1, offset: 0, limit: PAGE_SIZE }),
    );
    fireEvent.click(screen.getByRole("button", { name: strings.error.retry }));

    expect((await screen.findAllByText("Recovered")).length).toBeGreaterThan(0);
  });
});
