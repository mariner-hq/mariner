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
import { makeMovieEntry } from "@/test/factories";
import { renderWithProvider } from "@/test/render-page";
import { apiOk } from "@/test/api";
import { strings } from "@/lib/strings";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));
vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { SmartPlaylistDetailPage } from "../SmartPlaylistDetailPage";

const mocks = createClientMocks(clientRef.current!);
const getByIdMock = mocks("smart_playlists.getById.get");
const itemsGetMock = mocks("smart_playlists.items.get");
const deletePlaylistMock = mocks("smart_playlists.deleteById.delete");

const PAGE_SIZE = 24;

/** Silences the harness's "no notFoundComponent" warning when a test
 *  navigates to a route that isn't in the mini route tree. */
const NotFoundStub = () => null;
const PLAYLIST = {
  id: "pl-1",
  name: "Sci-Fi",
  rules: [{ field: "genre", operator: "in", value: ["Sci-Fi"] }],
  sort_order: null,
  created_at: 1,
  updated_at: 1,
};

beforeEach(() => {
  getByIdMock.mockReset();
  itemsGetMock.mockReset();
  deletePlaylistMock.mockReset();
  getByIdMock.mockResolvedValue(apiOk(PLAYLIST));
  itemsGetMock.mockResolvedValue(apiOk({ items: [makeMovieEntry({ id: "item-1", title: "Example Title" })], total: 1, offset: 0, limit: PAGE_SIZE }));
});

// Mirrors the app's route nesting (router.ts): auth-guard → shell →
// smart-playlists/$id, so the page's `useParams({ from: ... })` resolves.
function renderSmartPlaylistDetailPage(id = "pl-1") {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const playlistRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/smart-playlists/$id",
    component: SmartPlaylistDetailPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([playlistRoute])])]),
    history: createMemoryHistory({ initialEntries: [`/smart-playlists/${id}`] }),
    defaultNotFoundComponent: NotFoundStub,
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("SmartPlaylistDetailPage", () => {
  it("renders the name, auto-updating badge, rule summary, and items", async () => {
    renderSmartPlaylistDetailPage();

    expect(await screen.findByRole("heading", { name: /Sci-Fi/ })).toBeInTheDocument();
    expect(screen.getByText(strings.collections.autoUpdating)).toBeInTheDocument();
    const expectedSummary = strings.collections.ruleSummary([
      strings.collections.ruleFieldSummary(strings.collections.ruleFieldLabels.genre, strings.collections.operatorLabels.in, strings.collections.ruleValues(["Sci-Fi"])),
    ]);
    expect(screen.getByText(expectedSummary)).toBeInTheDocument();
    expect(screen.getAllByText("Example Title").length).toBeGreaterThan(0);
  });

  it("shows the empty evaluation state when nothing matches", async () => {
    itemsGetMock.mockResolvedValue(apiOk({ items: [], total: 0, offset: 0, limit: PAGE_SIZE }));

    renderSmartPlaylistDetailPage();

    expect(await screen.findByText(strings.collections.noMatchesTitle)).toBeInTheDocument();
  });

  it("shows the not-found state for a missing playlist", async () => {
    getByIdMock.mockResolvedValue({ data: undefined, error: { code: "not_found", message: "not found" } });

    renderSmartPlaylistDetailPage();

    expect(await screen.findByText(strings.detail.notFound)).toBeInTheDocument();
  });

  it("offers load more when more items match", async () => {
    itemsGetMock.mockResolvedValue(apiOk({ items: [makeMovieEntry({ id: "item-1" })], total: 30, offset: 0, limit: PAGE_SIZE }));

    renderSmartPlaylistDetailPage();

    expect(await screen.findByRole("button", { name: strings.library.loadMore })).toBeInTheDocument();
  });

  it("deletes the playlist after confirmation", async () => {
    deletePlaylistMock.mockResolvedValue(apiOk(undefined));
    renderSmartPlaylistDetailPage();

    fireEvent.click(await screen.findByRole("button", { name: strings.collections.deletePlaylist }));
    fireEvent.click(screen.getAllByRole("button", { name: strings.collections.deletePlaylist })[1]);

    await waitFor(() => expect(deletePlaylistMock).toHaveBeenCalledWith("pl-1"));
  });
});
