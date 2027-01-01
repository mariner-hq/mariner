import { beforeEach, describe, expect, it, vi } from "vitest";
import { fireEvent, screen, waitFor } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { makeMovieEntry, makeShow, makeTvEntry } from "@/test/factories";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";
import { DEFAULT_SORT } from "@/lib/browse-model";
import { validateBrowseSearch } from "@/lib/browse-search";
import { BROWSE_PAGE_SIZE } from "@/hooks/use-browse";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { CollectionDetailPage } from "../CollectionDetailPage";

const mocks = createClientMocks(clientRef.current!);
const getByIdMock = mocks("collections.getById.get");
const browseListMock = mocks("browse.list.post");
const genresListMock = mocks("genres.list.get");
const itemsDeleteMock = mocks("collections.items.deleteById.delete");
const deleteCollectionMock = mocks("collections.deleteById.delete");

const COLLECTION = { id: "col-1", name: "Sci-Fi Favorites", item_count: 2, created_at: 1, updated_at: 1 };
const MOVIE = makeMovieEntry({ id: "item-1", title: "Example Movie" });
const SHOW = makeTvEntry({ show: makeShow({ id: "show-1", title: "Example Show" }) });
const PAGE_SIZE = BROWSE_PAGE_SIZE;

/** Silences the harness's "no notFoundComponent" warning when a test
 *  navigates outside the mini route tree. */
const NotFoundStub = () => null;

beforeEach(() => {
  getByIdMock.mockReset();
  browseListMock.mockReset();
  genresListMock.mockReset();
  itemsDeleteMock.mockReset();
  deleteCollectionMock.mockReset();
  getByIdMock.mockResolvedValue(apiOk(COLLECTION));
  genresListMock.mockResolvedValue(apiOk([]));
  browseListMock.mockResolvedValue(apiOk({ items: [MOVIE, SHOW], total: 2, offset: 0, limit: PAGE_SIZE }));
});

// Mirrors the app's route nesting so `useParams({ from: "/auth-guard/shell/collections/$id" })` resolves.
function renderCollectionDetailPage(id = "col-1") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const collectionRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/collections/$id",
    validateSearch: (search: Record<string, unknown>) => validateBrowseSearch(search, DEFAULT_SORT),
    component: CollectionDetailPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([collectionRoute])])]),
    history: createMemoryHistory({ initialEntries: [`/collections/${id}`] }),
    defaultNotFoundComponent: NotFoundStub,
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("CollectionDetailPage", () => {
  it("renders the collection name, count, and mixed members", async () => {
    renderCollectionDetailPage();

    expect(await screen.findByRole("heading", { name: "Sci-Fi Favorites" })).toBeInTheDocument();
    expect(screen.getByText(strings.library.items(2))).toBeInTheDocument();
    expect(screen.getAllByText("Example Movie").length).toBeGreaterThan(0);
    expect(screen.getAllByText("Example Show").length).toBeGreaterThan(0);
    expect(browseListMock).toHaveBeenCalledWith(
      expect.objectContaining({ scope: { kind: "collection", id: "col-1" } }),
      { signal: expect.any(AbortSignal) },
    );
  });

  it("removes a member through the API with the always-visible remove button", async () => {
    itemsDeleteMock.mockResolvedValue(apiOk(undefined));
    renderCollectionDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.collections.removeItem("Example Movie") }));

    await waitFor(() => expect(itemsDeleteMock).toHaveBeenCalledWith("col-1", "item-1"));
  });

  it("removes a TV show member through the API", async () => {
    itemsDeleteMock.mockResolvedValue(apiOk(undefined));
    renderCollectionDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.collections.removeItem("Example Show") }));

    await waitFor(() => expect(itemsDeleteMock).toHaveBeenCalledWith("col-1", "show-1"));
  });

  it("keeps the collection available to retry after an empty 500", async () => {
    deleteCollectionMock.mockResolvedValueOnce({ response: new Response(null, { status: 500 }) })
      .mockResolvedValueOnce({ response: new Response(null, { status: 204 }) });
    renderCollectionDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.collections.deleteCollection }));
    // The dialog's confirm carries the same label as the header button — pick
    // the second occurrence (the dialog renders last).
    fireEvent.click(screen.getAllByRole("button", { name: strings.collections.deleteCollection })[1]);

    expect(await screen.findByRole("alert")).toBeVisible();
    expect(screen.getByRole("dialog")).toBeVisible();
    fireEvent.click(screen.getAllByRole("button", { name: strings.collections.deleteCollection })[1]);
    await waitFor(() => expect(deleteCollectionMock).toHaveBeenNthCalledWith(2, "col-1"));
  });

  it("offers load more when the collection has more than a page of members", async () => {
    browseListMock.mockResolvedValue(apiOk({ items: [MOVIE], total: 30, offset: 0, limit: PAGE_SIZE }));
    renderCollectionDetailPage();

    expect(await screen.findByRole("button", { name: strings.pagination.loadMore })).toBeInTheDocument();
  });
});
