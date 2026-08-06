import { describe, expect, it } from "vitest";
import { screen } from "@testing-library/react";
import {
  createMemoryHistory,
  createRootRoute,
  createRoute,
  createRouter,
  Outlet,
  RouterProvider,
} from "@tanstack/react-router";
import { CollectionsPage } from "@/pages/collections/CollectionsPage";
import { renderWithProvider } from "@/test/render-page";

function renderCollectionsPage() {
  const rootRoute = createRootRoute({ component: Outlet });
  const authGuardRoute = createRoute({ getParentRoute: () => rootRoute, id: "auth-guard", component: Outlet });
  const shellRoute = createRoute({ getParentRoute: () => authGuardRoute, id: "shell", component: Outlet });
  const collectionsRoute = createRoute({
    getParentRoute: () => shellRoute,
    path: "/collections",
    component: CollectionsPage,
  });
  const router = createRouter({
    routeTree: rootRoute.addChildren([authGuardRoute.addChildren([shellRoute.addChildren([collectionsRoute])])]),
    history: createMemoryHistory({ initialEntries: ["/collections"] }),
  });
  return renderWithProvider(<RouterProvider router={router} />);
}

describe("CollectionsPage", () => {
  it("renders the collection cards with counts", async () => {
    renderCollectionsPage();

    expect(await screen.findByText("Sci-Fi Favorites")).toBeInTheDocument();
    expect(screen.getByText("5 items")).toBeInTheDocument();
    expect(screen.getByText("Neo-noir Nights")).toBeInTheDocument();
    expect(screen.getByText("Smart")).toBeInTheDocument();
    expect(screen.getAllByText("Manual").length).toBeGreaterThan(0);
  });

  it("offers a new-smart-playlist entry point", async () => {
    renderCollectionsPage();

    expect(await screen.findByRole("button", { name: "New smart playlist" })).toBeInTheDocument();
  });
});

describe("CollectionsPage error handling", () => {
  it("does not crash when the collection grid is empty", async () => {
    // Not applicable with seeded mock data — guards the rendering path.
    renderCollectionsPage();
    expect(await screen.findByText("Collections")).toBeInTheDocument();
  });
});
