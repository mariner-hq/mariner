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

import { GuestShowPage } from "@/pages/guest/GuestShowPage";
import { renderWithProvider } from "@/test/render-page";

const mocks = createClientMocks(clientRef.current!);
const showGetMock = mocks("share.shows.getById.get");

function renderShow() {
  const rootRoute = createRootRoute({ component: Outlet });
  const showRoute = createRoute({
    getParentRoute: () => rootRoute,
    path: "/share/$token/show/$showId",
    component: GuestShowPage,
  });
  const stub = (path: string) =>
    createRoute({ getParentRoute: () => rootRoute, path, component: () => null });
  const router = createRouter({
    routeTree: rootRoute.addChildren([
      showRoute,
      stub("/share/$token/season/$seasonId"),
      stub("/share/$token/watch/$id"),
    ]),
    history: createMemoryHistory({ initialEntries: ["/share/tok/show/s-1"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

beforeEach(() => {
  showGetMock.mockReset();
});

describe("GuestShowPage", () => {
  it("renders the show with its seasons", async () => {
    showGetMock.mockResolvedValue(
      apiOk({
        show: { id: "s-1", title: "The Show" },
        seasons: [
          { id: "se-1", show_id: "s-1", season_number: 1, name: null },
          { id: "se-2", show_id: "s-1", season_number: 2, name: "The Return" },
        ],
        cast: [],
        crew: [],
        trailers: [],
        companies: [],
        genres: [],
      }),
    );

    renderShow();

    expect(await screen.findByText("The Show")).toBeInTheDocument();
    expect(screen.getByText("Season 1")).toBeInTheDocument();
    expect(screen.getByText("The Return")).toBeInTheDocument();
  });
});
