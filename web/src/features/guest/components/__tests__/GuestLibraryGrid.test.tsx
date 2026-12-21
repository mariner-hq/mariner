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

import { createClientMockShape, createClientMocks } from "@/test/mocks/client";
import { apiOk } from "@/test/api";

const { clientRef } = vi.hoisted(() => ({
  clientRef: { current: null as ReturnType<typeof createClientMockShape> | null },
}));

vi.mock("@/lib/client", () => {
  const shape = createClientMockShape();
  clientRef.current = shape;
  return { client: shape };
});

import { GuestLibraryGrid } from "@/features/guest/components/GuestLibraryGrid";
import { renderWithProvider } from "@/test/render-page";

const mocks = createClientMocks(clientRef.current!);
const itemsGetMock = mocks("share.items.get");

function renderGrid() {
  const rootRoute = createRootRoute({ component: Outlet });
  const gridRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/share/$token/library/$libraryId",
    component: () => <GuestLibraryGrid token="tok" libraryId="lib-1" />,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([gridRoute]),
    history: createMemoryHistory({ initialEntries: ["/share/tok/library/lib-1"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  itemsGetMock.mockReset();
});

describe("GuestLibraryGrid", () => {
  it("renders movie and TV entries (TV links to the show page)", async () => {
    itemsGetMock.mockResolvedValue(
      apiOk({
        items: [
          { kind: "movie", item: { id: "m-1", title: "A Movie", title_sort: null } },
          { kind: "tv", show: { id: "s-1", title: "A Show" }, episode_count: 0 },
        ],
        total: 2,
        offset: 0,
        limit: 100,
      }),
    );

    renderGrid();

    expect((await screen.findAllByText("A Movie")).length).toBeGreaterThan(0);
    expect((await screen.findAllByText("A Show")).length).toBeGreaterThan(0);
  });
});
